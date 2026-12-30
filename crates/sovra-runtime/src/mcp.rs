//! Connected services: web addresses and programs on this computer.
//!
//! The screen only sends [`sovra_core::mcp::McpCommand`]. This task owns HTTP,
//! the loopback sign-in listeners, the saved list and the credential store.
//! Tokens, header values and program settings are never written to events or
//! logs. Tool calls, sign-in waits and every program run in their own tasks, and
//! reconnects are queued one per message so other commands interleave. Connecting
//! to a web address still runs on the actor, one request at a time.
//! Design: `docs/connected-services.md`.

mod builtin;
mod calls;
mod database;
mod endpoints;
mod offered;
pub(crate) use offered::FILE as OFFERED_FILE;
mod pi_deployment;
mod pi_discovery;
mod pi_pairing;
mod programs;
pub(crate) use programs::resolve_program;
mod raspberry_pi;
mod renewal;
mod sample;
pub use raspberry_pi::{PiPrograms, run_raspberry_pi_mcp_server};

pub use database::run_local_database_mcp_server;
pub use sample::{SAMPLE_SERVER_FLAG, run_sample_mcp_server};

pub(crate) use calls::{AppCall, AppEnd, Away};
use renewal::CanRenew;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use serde_json::{Value, json};
use sovra_core::auth::{callback_page, constant_time_str_eq};
use sovra_core::mcp::{
    ACCEPT_HEADER, AuthorizationServer, ConnectFailure, DraftSetup, Grant, ImportProblem,
    InitializeOutcome, MAX_SERVICES, METHOD_HEADER, McpCommand, McpEvent, McpPhase, McpService,
    McpState, McpTransport, NAME_HEADER, PROTOCOL_HEADER, PROTOCOL_LEGACY, PROTOCOL_MODERN,
    RegistrationChoice, RegistrationOffer, RemoteCall, RemoteOutput, RemoteToolCaller, Renewal,
    SIGN_IN_PAGE_IS_OPEN, SecretKind, SecretRecord, SignInCallback, TOOL_FAILED_TEXT, ToolOffer,
    WorkflowAccess, accept_secret, approval_fingerprint_with_values, authorization_issuer_ok,
    authorization_server_metadata_url, check_service_address, choose_registration,
    dynamic_registration_document, env_name_allowed, expand_home, first_reply_left_out,
    header_allowed, header_field_value, initialize_request, initialized_notification,
    interpret_initialize, json_from_body, json_from_sse_for, mirrored_name, name_for_program,
    parse_authorization_server, parse_protected_resource, parse_server_settings_on,
    parse_sign_in_callback, parse_tool_list_bounded, parse_tool_text, parse_tool_widget,
    program_display, program_id_for, protected_resource_well_known_urls, request_origin,
    resource_metadata_parameter, rpc_result, s256_challenge, secret_storage_id, service_id_for,
    token_may_be_sent, tools_list_request,
};
use sovra_core::models::ModelSecret;
use sovra_core::workflows::{builtin_actions, with_connected};
use sovra_core::{AgUiWidget, Event};
use sovra_providers::{ModelRepository, SignInProof};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::workflows::{ActionsKeeper, LiveActions};

const CATALOGUE_ID: &str = "mcp-catalogue";
const BODY_LIMIT: usize = 1024 * 1024;
/// Tests use a short one, so a tool that answers after it proves that tool
/// calls have their own limit without a test half a minute long.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 4 } else { 20 });
/// Tool calls kept waiting for one service while its connection is repaired.
const MAX_PARKED_CALLS: usize = 32;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// A tool may work for a while (a search, a report); programs get the same.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// How long one silent connection may hold a place at the sign-in door.
const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections to the sign-in door read at once; more wait their turn.
const CALLBACK_CONNECTIONS: usize = 8;
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
const LOOPBACK_LIMIT: usize = 8 * 1024;
const CATALOGUE_VERSION: u32 = 1;

type CallReply = tokio::sync::oneshot::Sender<Result<RemoteOutput, String>>;
type RequestReply = tokio::sync::oneshot::Sender<Result<sovra_core::mcp::ServiceReply, String>>;

/// What came of reading the saved list when Sovra started.
struct Begun {
    /// To tell the person at the first screen that asks for the list.
    problem: Option<String>,
}

/// Something that needs a service and waits until its connection or its sign-in has
/// been put right.
enum Waiting {
    Call {
        request: RemoteCall,
        reply: Option<CallReply>,
        /// It was turned away once already and is made a last time.
        retried: bool,
    },
    Request {
        request: sovra_core::mcp::RemoteRequest,
        reply: RequestReply,
        retried: bool,
    },
    /// A workflow asked to be told when the service can be used.
    Ready(calls::ReadyReply),
}

enum Input {
    PiTrust {
        request_id: u64,
        question: raspberry_pi::access::TrustQuestion,
    },
    PiPaired {
        request_id: u64,
        result: Result<(), String>,
    },
    Command(McpCommand),
    /// Sovra started (see [`McpRuntime::begin`]).
    Begin,
    /// Sovra was unlocked (see [`McpRuntime::unlocked`]).
    Unlocked,
    Invoke {
        request: RemoteCall,
        reply: CallReply,
    },
    /// A resource or prompt request from a session.
    Request {
        request: sovra_core::mcp::RemoteRequest,
        reply: RequestReply,
    },
    /// A workflow is about to use a service.
    Ready {
        service: String,
        reply: calls::ReadyReply,
    },
    /// A workflow is about to make a call, and has just read what the service offers.
    MayCall(Box<calls::MayCall>),
    /// News from a program task.
    Program(programs::ProgramUpdate),
    /// A sign-in page came back (or timed out) for one service.
    SignedIn {
        id: String,
        /// Which wait this is, so a late answer from a replaced one is ignored.
        generation: u64,
        pending: Box<PendingSignIn>,
        outcome: Result<SignInCallback, ConnectFailure>,
    },
    /// A tool call found the service no longer accepts what Sovra holds.
    CallFailed {
        id: String,
        /// The legacy session the call used, when it had one.
        session: Option<String>,
        /// Which access the call used (see `renewal::AccessNote`).
        access: u64,
        kind: CallFailure,
        /// The call itself, still unanswered, to make once more when the
        /// connection has been repaired.
        again: Option<Box<Waiting>>,
    },
    /// The service took access that had only just been renewed.
    AccessTaken {
        id: String,
        access: u64,
    },
    /// One request of a connection came back from its task.
    Connected {
        id: String,
        /// Which attempt this is, so an answer for a service that was removed,
        /// paused or connected afresh meanwhile is ignored.
        generation: u64,
        step: Box<Step>,
    },
    /// The person's home folder, read once by the app.
    Home(Option<PathBuf>),
}

/// The answer to the one request a connection has on the wire. Connecting is a
/// chain of these: each is made from a task of its own and handed back here, so
/// an address that never answers holds up nothing but its own card.
enum Step {
    LocalFailed(String),
    LocalChecked {
        address: &'static str,
        host: sovra_core::plugins::HostProbe,
        service: sovra_core::plugins::ServiceProbe,
        resume_saved: bool,
    },
    /// The first request: the tool list (current protocol) or `initialize`.
    Greeted {
        requested: &'static str,
        reply: Result<Reply, ConnectFailure>,
        bearer: Option<String>,
        authorized: bool,
        retried: bool,
    },
    /// Where the service says to sign in; `None` when it names nowhere.
    SignInFound(Result<Option<AuthorizationServer>, ConnectFailure>),
    /// Sovra introduced itself to the sign-in service.
    Registered(Result<Registration, ConnectFailure>),
    /// The sign-in page's code was traded for access, and maybe the means to renew it.
    Exchanged {
        signed_in: Option<(Grant, Option<Renewal>)>,
        issuer: String,
        resource: String,
    },
    /// The tool list, asked for after the greeting.
    Listed {
        protocol: &'static str,
        session: Option<String>,
        server_name: Option<String>,
        request_id: u64,
        reply: Result<Reply, ConnectFailure>,
    },
}

struct Registration {
    /// Already listening for the sign-in page to come back.
    listener: TcpListener,
    port: u16,
    /// Sovra asked to be let renew access.
    renews: bool,
    reply: Reply,
}

/// What a connection step needs to reach one service, copied out of the actor
/// so the request can be made from a task.
struct Wire {
    http: reqwest::Client,
    address: String,
    headers: Vec<(String, String)>,
}

impl Wire {
    async fn post(
        &self,
        protocol: &str,
        session: Option<&str>,
        bearer: Option<&str>,
        body: &Value,
    ) -> Result<Reply, ConnectFailure> {
        let response = mcp_request(
            &self.http,
            &self.address,
            protocol,
            session,
            bearer,
            &self.address,
            body,
            &self.headers,
            REQUEST_TIMEOUT,
        )
        .ok_or(ConnectFailure::Unreachable)?
        .send()
        .await
        .map_err(|_| ConnectFailure::Unreachable)?;
        reply_from(response).await
    }
}

/// Why a web tool call says the connection itself needs repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallFailure {
    /// The saved sign-in or secret was refused.
    SignInExpired,
    /// The service forgot the session (it restarted).
    SessionLost,
}

/// Everything needed to finish a sign-in once the browser comes back.
struct PendingSignIn {
    server: AuthorizationServer,
    client: SavedClient,
    redirect: String,
    resource: String,
    proof: SignInProof,
}

/// Every connection as it is now, for what decides beside the actor. The actor replaces
/// the list; readers only look.
#[derive(Debug, Clone, Default)]
pub(crate) struct ServicesNow(Arc<RwLock<Arc<Vec<McpService>>>>);

impl ServicesNow {
    pub(crate) fn now(&self) -> Arc<Vec<McpService>> {
        Arc::clone(
            &self
                .0
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    pub(crate) fn put(&self, services: Vec<McpService>) {
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(services);
    }
}

/// Connected tools a chat turn may call. The actor replaces the list; readers clone it.
#[derive(Debug, Default)]
struct ToolBoard {
    services: ServicesNow,
    offers: RwLock<Vec<ToolOffer>>,
    pi_services: RwLock<HashMap<String, sovra_core::raspberry_pi::PiSetup>>,
    pi_sessions: RwLock<HashMap<String, String>>,
}

impl ToolBoard {
    /// Offers one session may use: every service's tools, except that a Raspberry Pi
    /// service answers only the chat that paired it, and its deploy tool is not an
    /// ordinary offer.
    fn offers_for(&self, session: &str) -> Vec<ToolOffer> {
        self.snapshot()
            .into_iter()
            .filter(|offer| {
                self.pi_allowed(session, &offer.service_id)
                    && (offer.tool.name != "deploy_project"
                        || !self
                            .pi_services
                            .read()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .contains_key(&offer.service_id))
            })
            .collect()
    }

    fn pi_allowed(&self, session: &str, service: &str) -> bool {
        let pis = self
            .pi_services
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !pis.contains_key(service) {
            return true;
        }
        self.pi_sessions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(session)
            .is_some_and(|id| id == service)
    }

    fn snapshot(&self) -> Vec<ToolOffer> {
        self.offers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn replace(&self, offers: Vec<ToolOffer>) {
        *self
            .offers
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = offers;
    }
}

/// Forwards a chat-turn tool call to the actor. Holds no secrets.
#[derive(Clone)]
pub(crate) struct ServiceCaller {
    inbox: Sender<Input>,
}

impl std::fmt::Debug for ServiceCaller {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ServiceCaller")
    }
}

#[async_trait::async_trait]
impl RemoteToolCaller for ServiceCaller {
    async fn call(&self, request: RemoteCall) -> Result<RemoteOutput, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.inbox
            .send(Input::Invoke { request, reply: tx })
            .await
            .map_err(|_| TOOL_FAILED_TEXT.to_owned())?;
        rx.await.map_err(|_| TOOL_FAILED_TEXT.to_owned())?
    }

    async fn request(
        &self,
        request: sovra_core::mcp::RemoteRequest,
    ) -> Result<sovra_core::mcp::ServiceReply, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.inbox
            .send(Input::Request { request, reply: tx })
            .await
            .map_err(|_| TOOL_FAILED_TEXT.to_owned())?;
        rx.await.map_err(|_| TOOL_FAILED_TEXT.to_owned())?
    }
}

/// Connected services as seen from outside the MCP runtime: current offers per
/// session and the caller that reaches them.
#[derive(Clone)]
pub(crate) struct RemoteTools {
    board: Arc<ToolBoard>,
    caller: Arc<ServiceCaller>,
}

impl RemoteTools {
    pub(crate) fn offers_for(&self, session: &str) -> Vec<ToolOffer> {
        self.board.offers_for(session)
    }

    pub(crate) fn caller(&self) -> Arc<dyn RemoteToolCaller> {
        Arc::clone(&self.caller) as Arc<dyn RemoteToolCaller>
    }
}

impl std::fmt::Debug for RemoteTools {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RemoteTools")
    }
}

pub(crate) struct McpRuntime {
    inbox: Sender<Input>,
    task: tokio::task::JoinHandle<()>,
    board: Arc<ToolBoard>,
    caller: Arc<ServiceCaller>,
    actions: LiveActions,
}

impl McpRuntime {
    #[cfg(test)]
    pub(crate) fn start(
        repository: Option<ModelRepository>,
        catalogue_path: Option<PathBuf>,
        sample_program: Option<PathBuf>,
        environment: Option<crate::terminal::LoginEnvironment>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        Self::start_with_vault(
            repository,
            catalogue_path,
            sample_program,
            environment,
            events,
            handle,
            sovra_core::SharedVaultCipher::plaintext(),
        )
    }

    pub(crate) fn start_with_vault(
        repository: Option<ModelRepository>,
        catalogue_path: Option<PathBuf>,
        sample_program: Option<PathBuf>,
        environment: Option<crate::terminal::LoginEnvironment>,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
        file_vault: sovra_core::SharedVaultCipher,
    ) -> Self {
        let (inbox, rx) = async_channel::unbounded();
        let board = Arc::new(ToolBoard::default());
        let caller = Arc::new(ServiceCaller {
            inbox: inbox.clone(),
        });
        let mut actor = Actor::new(
            handle.clone(),
            inbox.downgrade(),
            events,
            Vault::new(repository),
            Arc::clone(&board),
        );
        actor.file_vault = file_vault;
        actor.catalogue_path = catalogue_path;
        actor.sample_program = sample_program;
        actor.environment = environment;
        let actions = actor.actions.list();
        let task = handle.spawn(actor.run(rx));
        Self {
            inbox,
            task,
            board,
            caller,
            actions,
        }
    }

    /// Reads the saved list and connects what is on, for the workflows that start by
    /// themselves: they do not wait for somebody to open a window. A screen that asks for
    /// the list afterwards ([`McpCommand::Load`]) is given what was read here.
    pub(crate) fn begin(&self) {
        let _ = self.inbox.try_send(Input::Begin);
    }

    /// For when Sovra is unlocked: reads the saved list if it could not be read before,
    /// so that a workflow which starts by itself has its connected apps.
    pub(crate) fn unlocked(&self) -> impl Fn() + Send + Sync + 'static {
        let inbox = self.inbox.downgrade();
        move || {
            if let Some(inbox) = inbox.upgrade() {
                let _ = inbox.try_send(Input::Unlocked);
            }
        }
    }

    /// What workflows may use, connected apps included, as it is at any moment.
    pub(crate) fn workflow_actions(&self) -> LiveActions {
        self.actions.clone()
    }

    /// Every connection, as it is whenever it is read.
    pub(crate) fn services(&self) -> ServicesNow {
        self.board.services.clone()
    }

    pub(crate) fn handle(&self, command: McpCommand) {
        if let McpCommand::SelectRaspberryPi {
            session_id,
            service_id,
        } = &command
        {
            self.board
                .pi_sessions
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(session_id.clone(), service_id.clone());
        }
        let _ = self.inbox.try_send(Input::Command(command));
    }

    pub(crate) fn offers_for(&self, session: &str) -> Vec<ToolOffer> {
        self.board.offers_for(session)
    }

    /// The person's home folder, so `~/Documents` in a program's settings means
    /// their Documents. The app reads it once and it is passed down to here.
    pub(crate) fn set_home(&self, home: Option<PathBuf>) {
        let _ = self.inbox.try_send(Input::Home(home));
    }

    /// Forgets which Raspberry Pi a chat picked, for when that chat is deleted.
    /// Without it the list gains an entry per chat for as long as the app runs.
    pub(crate) fn forget_session(&self, session_id: &str) {
        self.board
            .pi_sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(session_id);
    }

    /// Every current offer, for tests that check the board.
    #[cfg(test)]
    pub(crate) fn offers(&self) -> Vec<ToolOffer> {
        self.board.snapshot()
    }

    /// A handle another runtime (the Code tab's) keeps to see offers and call tools.
    pub(crate) fn remote_tools(&self) -> RemoteTools {
        RemoteTools {
            board: Arc::clone(&self.board),
            caller: Arc::clone(&self.caller),
        }
    }

    pub(crate) fn caller(&self) -> Arc<ServiceCaller> {
        Arc::clone(&self.caller)
    }

    pub(crate) async fn stop(&mut self) {
        self.inbox.close();
        let _ = (&mut self.task).await;
    }
}

impl Drop for McpRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        // An address that does not answer at all is given up sooner than one
        // that is merely slow: connecting still happens on the actor.
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .expect("the HTTP client uses the rustls defaults and does not follow redirects")
}

struct Actor {
    handle: tokio::runtime::Handle,
    /// Weak, so the actor never keeps its own inbox open after the runtime stops.
    inbox: async_channel::WeakSender<Input>,
    events: Sender<Event>,
    http: reqwest::Client,
    vault: Vault,
    file_vault: sovra_core::SharedVaultCipher,
    /// The saved list; `None` keeps it in the credential store (tests).
    catalogue_path: Option<PathBuf>,
    /// Sovra's own executable, which serves the built-in sample.
    sample_program: Option<PathBuf>,
    environment: Option<crate::terminal::LoginEnvironment>,
    services: Vec<Live>,
    /// Fresh host checks. Not written into the saved service list.
    local_reports: Vec<sovra_core::plugins::LocalServiceReport>,
    board: Arc<ToolBoard>,
    /// Where workflows read what they may use.
    actions: ActionsKeeper,
    /// The services as they were when `actions` was last made.
    in_actions: Option<Vec<McpService>>,
    /// The list was read when Sovra started, and no screen has asked for it yet.
    begun: Option<Begun>,
    /// The saved services are not in `services`: Sovra is, or was, locked. They are read
    /// before anything else is done once it is not (see [`Actor::input`]).
    unread: bool,
    next_rpc: u64,
    /// One sign-in waiter per service, so several sign-ins can be open at once.
    listeners: HashMap<String, (u64, tokio::task::JoinHandle<()>)>,
    /// The request each connecting service has on the wire (see [`Step`]).
    connects: HashMap<String, (u64, tokio::task::JoinHandle<()>)>,
    /// What waits for a service whose connection or sign-in is being put right.
    waiting: HashMap<String, Vec<Waiting>>,
    /// Sign-ins being renewed (see [`renewal`]). They are finished, never cancelled.
    renewals: tokio::task::JoinSet<renewal::Renewed>,
    /// The one renewal each service may have under way.
    renewing: HashMap<String, renewal::Renewing>,
    home: Option<PathBuf>,
    /// Running programs by service id. Dropping one stops it.
    programs: HashMap<String, programs::ProgramHandle>,
    /// Numbers each program start and sign-in wait (see `Input::SignedIn`).
    next_generation: u64,
    /// Aborted on actor drop, including a forced runtime shutdown.
    pi_searches: tokio::task::JoinSet<()>,
    pi_pairing: Option<pi_pairing::PendingPairing>,
    pi_pairing_generation: u64,
}

impl Drop for Actor {
    fn drop(&mut self) {
        for (_, task) in self.connects.values() {
            task.abort();
        }
        for (_, task) in self.listeners.values() {
            task.abort();
        }
    }
}

struct Live {
    service: McpService,
    protocol: String,
    session: Option<String>,
    issuer: String,
    auth: Option<AuthorizationServer>,
    named_by_person: bool,
    uses_static: bool,
    /// Fingerprint of the program the person approved (see `approval_fingerprint`).
    approved: Option<String>,
    /// Extra headers for a web address, from the keychain. Never in events.
    headers: Vec<(String, String)>,
    /// The person asked for this connection just now. Only then may a sign-in
    /// page be opened; a start-up reconnect shows the Sign in button instead.
    interactive: bool,
    /// What is known about the saved access.
    access: renewal::AccessNote,
}

impl Live {
    fn new(service: McpService) -> Self {
        Self {
            service,
            protocol: PROTOCOL_MODERN.to_owned(),
            session: None,
            issuer: String::new(),
            auth: None,
            named_by_person: true,
            uses_static: false,
            approved: None,
            headers: Vec::new(),
            interactive: false,
            access: renewal::AccessNote::default(),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CatalogueEntry {
    id: String,
    name: String,
    address: String,
    issuer: String,
    #[serde(default)]
    transport: McpTransport,
    #[serde(default = "enabled_by_default")]
    enabled: bool,
    #[serde(default)]
    disabled_tools: Vec<String>,
    #[serde(default)]
    header_names: Vec<String>,
    #[serde(default)]
    approved: Option<String>,
    /// What the person lets workflows do here.
    #[serde(default)]
    workflows: WorkflowAccess,
}

impl CatalogueEntry {
    /// Whether this entry is still about the address or the program it was made for. An
    /// id is made from those, so an entry changed by hand gives itself away.
    fn is_about_the_same(&self) -> bool {
        let made_for = match &self.transport {
            McpTransport::Web => service_id_for(&self.address),
            McpTransport::Program { command, args, .. } => program_id_for(command, args),
        };
        self.id == made_for
    }
}

/// Whether nothing about a service changed that a workflow goes by. How its connection is
/// doing is no part of that: a call waits for it.
fn is_the_same_to_workflows(before: &McpService, now: &McpService) -> bool {
    before.id == now.id
        && before.name == now.name
        && before.address == now.address
        && before.enabled == now.enabled
        && before.workflows == now.workflows
        && before.disabled_tools == now.disabled_tools
        && before.tools == now.tools
}

const fn enabled_by_default() -> bool {
    true
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CatalogueFile {
    version: u32,
    services: Vec<CatalogueEntry>,
}

/// How one sign-in service knows this copy of Sovra.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SavedClient {
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
    /// The port of this computer that was named as the way back from the sign-in page.
    /// It is used again when it is free: some services accept no other.
    #[serde(default)]
    port: Option<u16>,
    /// Sovra asked to be let renew access when it introduced itself.
    #[serde(default)]
    renews: bool,
    /// The person typed these details.
    #[serde(default)]
    by_person: bool,
}

impl SavedClient {
    const fn named(client_id: String) -> Self {
        Self {
            client_id,
            client_secret: None,
            port: None,
            renews: false,
            by_person: false,
        }
    }

    /// Known to the service, but not as something that may renew access. An older Sovra
    /// introduced itself like that.
    const fn should_ask_to_renew(&self, server: &AuthorizationServer) -> bool {
        server.offers_renewal
            && server.registration_endpoint.is_some()
            && !self.renews
            && !self.by_person
    }
}

struct Reply {
    status: u16,
    session: Option<String>,
    www_authenticate: String,
    location: Option<String>,
    body: String,
}

enum Vault {
    Memory(HashMap<String, String>),
    Repository(ModelRepository),
}

impl Vault {
    fn new(repository: Option<ModelRepository>) -> Self {
        repository.map_or_else(|| Self::Memory(HashMap::new()), Self::Repository)
    }

    async fn get(&self, id: &str) -> Option<String> {
        match self {
            Self::Memory(map) => map.get(id).filter(|value| !value.is_empty()).cloned(),
            Self::Repository(repository) => {
                let repository = repository.clone();
                let id = id.to_owned();
                let secret = tokio::task::spawn_blocking(move || repository.named_secret(&id))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                (!secret.0.is_empty()).then_some(secret.0)
            }
        }
    }

    /// Whether the value is now saved (an empty value is never saved).
    async fn put(&mut self, id: &str, value: &str) -> bool {
        if value.is_empty() {
            return true;
        }
        match self {
            Self::Memory(map) => {
                map.insert(id.to_owned(), value.to_owned());
                true
            }
            Self::Repository(repository) => {
                let repository = repository.clone();
                let id = id.to_owned();
                let secret = ModelSecret(value.to_owned());
                let saved =
                    tokio::task::spawn_blocking(move || repository.set_credential(&id, &secret))
                        .await;
                matches!(saved, Ok(Ok(())))
            }
        }
    }

    async fn delete(&mut self, id: &str) {
        match self {
            Self::Memory(map) => {
                map.remove(id);
            }
            Self::Repository(repository) => {
                let repository = repository.clone();
                let id = id.to_owned();
                let _ =
                    tokio::task::spawn_blocking(move || repository.delete_credential(&id)).await;
            }
        }
    }
}

impl Actor {
    fn new(
        handle: tokio::runtime::Handle,
        inbox: async_channel::WeakSender<Input>,
        events: Sender<Event>,
        vault: Vault,
        board: Arc<ToolBoard>,
    ) -> Self {
        Self {
            handle,
            inbox,
            events,
            http: http_client(),
            vault,
            file_vault: sovra_core::SharedVaultCipher::plaintext(),
            catalogue_path: None,
            sample_program: None,
            environment: None,
            services: Vec::new(),
            local_reports: Vec::new(),
            board,
            actions: ActionsKeeper::new(),
            in_actions: None,
            begun: None,
            unread: false,
            next_rpc: 1,
            listeners: HashMap::new(),
            connects: HashMap::new(),
            waiting: HashMap::new(),
            renewals: tokio::task::JoinSet::new(),
            renewing: HashMap::new(),
            home: None,
            programs: HashMap::new(),
            next_generation: 1,
            pi_searches: tokio::task::JoinSet::new(),
            pi_pairing: None,
            pi_pairing_generation: 0,
        }
    }

    async fn run(mut self, rx: Receiver<Input>) {
        loop {
            tokio::select! {
                input = rx.recv() => {
                    let Ok(input) = input else {
                        break;
                    };
                    self.input(input).await;
                }
                Some(done) = self.renewals.join_next_with_id(), if !self.renewals.is_empty() => {
                    match done {
                        Ok((task, renewed)) => self.renewed(task, renewed).await,
                        Err(error) => self.renewal_was_lost(error.id()).await,
                    }
                }
            }
        }
        for (_, (_, listener)) in self.listeners.drain() {
            listener.abort();
        }
        for (_, (_, connecting)) in self.connects.drain() {
            connecting.abort();
        }
        // Dropping the handles stops every program and its children.
        self.programs.clear();
        self.finish_renewals().await;
    }

    async fn input(&mut self, input: Input) {
        // Whatever this is about, it is about the saved services, and not about the
        // empty list Sovra has while it is locked.
        if self.unread && !self.file_vault.is_locked() {
            let problem = self.read_saved().await;
            self.begun = Some(Begun { problem });
        }
        match input {
            // What there was to do is done above.
            Input::Unlocked => {}
            Input::PiTrust {
                request_id,
                question,
            } => self.pi_trust_question(request_id, question).await,
            Input::PiPaired { request_id, result } => self.pi_paired(request_id, result).await,
            Input::Command(command) => self.command(command).await,
            Input::Begin => {
                // A screen that was quicker has had it read already.
                if self.in_actions.is_none() {
                    let problem = self.read_saved().await;
                    self.begun = Some(Begun { problem });
                }
            }
            Input::Invoke { request, reply } => {
                self.perform_call(request, Some(reply), false).await;
            }
            Input::Request { request, reply } => {
                self.perform_request(request, reply, false).await;
            }
            Input::Ready { service, reply } => self.wanted(&service, reply).await,
            Input::MayCall(asked) => self.may_call(*asked).await,
            Input::Program(update) => self.program_update(update).await,
            Input::SignedIn {
                id,
                generation,
                pending,
                outcome,
            } => {
                self.complete_sign_in(id, generation, *pending, outcome)
                    .await;
            }
            Input::CallFailed {
                id,
                session,
                access,
                kind,
                again,
            } => {
                self.call_failed(&id, session, access, kind, again).await;
            }
            Input::AccessTaken { id, access } => {
                if let Some(live) = self.live_mut(&id)
                    && live.access.version == access
                {
                    live.access.untried = false;
                }
            }
            Input::Connected {
                id,
                generation,
                step,
            } => self.connected(id, generation, *step).await,
            Input::Home(home) => self.home = home,
        }
    }

    /// Queues a command behind whatever is already waiting.
    fn queue(&self, command: McpCommand) {
        if let Some(inbox) = self.inbox.upgrade() {
            let _ = inbox.try_send(Input::Command(command));
        }
    }

    async fn command(&mut self, command: McpCommand) {
        match command {
            McpCommand::PairRaspberryPi { setup, password } => {
                self.pair_raspberry_pi(setup, password).await;
            }
            McpCommand::ConfirmPiIdentity { request_id, accept } => {
                self.confirm_pi_identity(request_id, accept);
            }
            McpCommand::CancelPiPairing { request_id } => self.cancel_pi_pairing(request_id).await,
            McpCommand::DiscoverRaspberryPis => self.discover_raspberry_pis().await,
            McpCommand::SelectRaspberryPi { .. } => {}
            McpCommand::Load => self.load().await,
            McpCommand::Connect {
                name,
                address,
                secret,
            } => self.connect(name, address, secret).await,
            McpCommand::StartLocalHost { address } => self.start_requested_host(address).await,
            McpCommand::SubmitClientDetails {
                id,
                client_id,
                client_secret,
            } => self.submit_client(id, client_id, client_secret).await,
            McpCommand::SignIn { id } => self.sign_in(id).await,
            McpCommand::Remove { id } => self.remove(id).await,
            McpCommand::AddProgram {
                name,
                command,
                args,
                env,
                working_dir,
            } => {
                if self
                    .add_program(&name, command, args, env, working_dir, true)
                    .await
                {
                    self.emit(McpEvent::Notice(
                        "Added. Check the program below, then choose Run it.".to_owned(),
                    ))
                    .await;
                }
            }
            McpCommand::Import { text } => self.import(&text).await,
            McpCommand::SetUpDatabase(database) => self.set_up_database(database).await,
            McpCommand::AddSample => self.add_sample().await,
            McpCommand::AddRaspberryPi(setup) => self.add_raspberry_pi(&setup).await,
            McpCommand::Approve { id } => self.approve(&id).await,
            McpCommand::SetEnabled { id, enabled } => self.set_enabled(&id, enabled).await,
            McpCommand::SetToolEnabled { id, tool, enabled } => {
                self.set_tool_enabled(&id, tool, enabled).await;
            }
            McpCommand::LetWorkflows { id, access } => {
                if let Some(live) = self.live_mut(&id) {
                    live.service.workflows = access;
                    self.publish(&id).await;
                }
            }
            McpCommand::Reconnect { id } => self.reconnect(&id).await,
            McpCommand::Rename { id, name } => self.rename(&id, &name).await,
            McpCommand::CallTool {
                service_id,
                tool,
                arguments,
                session_id,
            } => {
                let request = RemoteCall {
                    service_id,
                    tool,
                    arguments,
                    session_id: session_id.unwrap_or_default(),
                };
                self.perform_call(request, None, false).await;
            }
        }
    }

    async fn discover_raspberry_pis(&mut self) {
        use sovra_core::raspberry_pi::DiscoveryEvent;
        while self.pi_searches.try_join_next().is_some() {}
        if !self.pi_searches.is_empty() {
            return;
        }
        self.emit(McpEvent::RaspberryPiDiscovery(DiscoveryEvent::Started))
            .await;
        let events = self.events.clone();
        self.pi_searches.spawn_on(
            async move {
                let result = pi_discovery::discover().await;
                let _ = events
                    .send(Event::Mcp(McpEvent::RaspberryPiDiscovery(
                        DiscoveryEvent::Finished(result),
                    )))
                    .await;
            },
            &self.handle,
        );
    }

    /// Tells a screen what is saved. Reads it first, unless that was done when Sovra
    /// started and no screen has asked since.
    async fn load(&mut self) {
        let problem = match self.begun.take() {
            Some(begun) => begun.problem,
            None => self.read_saved().await,
        };
        self.emit(McpEvent::Loaded(self.view_state())).await;
        if let Some(problem) = problem {
            self.emit(McpEvent::Notice(problem)).await;
        }
    }

    /// Reads the saved services and has each connected. Gives back what to tell the
    /// person when the list could not be used, and tells nobody anything itself.
    async fn read_saved(&mut self) -> Option<String> {
        // While Sovra is locked nothing is known of the services, and nobody is told that
        // there are none: a workflow that uses one would be taken for a broken one.
        self.unread = self.file_vault.is_locked();
        if self.unread {
            self.services.clear();
            return None;
        }
        let (entries, problem) = self.read_catalogue().await;
        let mut offered = self.read_offered().await;
        self.services = Vec::with_capacity(entries.len());
        for entry in entries {
            // What the person let workflows do is about this address and no other.
            let the_same = entry.is_about_the_same();
            let tools = offered.remove(&entry.id).filter(|_| the_same);
            let workflows = the_same.then_some(entry.workflows);
            let mut live = Live::new(McpService {
                id: entry.id,
                name: entry.name,
                address: entry.address,
                phase: McpPhase::Saved,
                message: McpPhase::Saved.label().to_owned(),
                transport: entry.transport,
                enabled: entry.enabled,
                disabled_tools: entry.disabled_tools,
                header_names: entry.header_names,
                tools: tools.unwrap_or_default(),
                workflows: workflows.unwrap_or_default(),
            });
            live.issuer = entry.issuer;
            live.approved = entry.approved;
            if !live.service.header_names.is_empty() {
                live.headers = self.read_settings(&live.service.id).await;
            }
            self.services.push(live);
        }
        self.sync_board();
        // One queued reconnect per service: a slow one never holds up the others,
        // and tool calls and screen commands interleave between them.
        for id in self.enabled_ids() {
            self.queue(McpCommand::Reconnect { id });
        }
        problem
    }

    fn enabled_ids(&self) -> Vec<String> {
        self.services
            .iter()
            .filter(|live| live.service.enabled)
            .map(|live| live.service.id.clone())
            .collect()
    }

    /// The saved list, and what to tell the person when it could not be used.
    async fn read_catalogue(&mut self) -> (Vec<CatalogueEntry>, Option<String>) {
        if let Some(path) = self.catalogue_path.clone() {
            let aad = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("services.json")
                .as_bytes()
                .to_vec();
            let readable = match tokio::fs::read(&path).await {
                Ok(raw) => match self
                    .file_vault
                    .decrypt_for(crate::vault::DOMAIN_MCP, &aad, &raw)
                {
                    Ok(bytes) => match serde_json::from_slice::<CatalogueFile>(&bytes) {
                        Ok(file) if file.version == CATALOGUE_VERSION => {
                            return (file.services, None);
                        }
                        // A list written by a newer Sovra, or a damaged one.
                        Ok(_) | Err(_) => false,
                    },
                    Err(sovra_core::VaultError::Locked) => {
                        // Preserve the encrypted list while the vault is locked.
                        return (Vec::new(), None);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "could not decrypt connected services list");
                        false
                    }
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                Err(error) => {
                    tracing::warn!(%error, "could not read connected services list");
                    false
                }
            };
            if !readable {
                // The next save replaces the file, so the list that could not be
                // read is moved aside first instead of being lost for good.
                let kept =
                    tokio::task::spawn_blocking(move || crate::terminal::set_file_aside(&path))
                        .await
                        .ok()
                        .flatten();
                tracing::warn!(
                    kept = kept.is_some(),
                    "unreadable connected services list; starting empty"
                );
                return (Vec::new(), Some(UNREADABLE_LIST_TEXT.to_owned()));
            }
        }
        // Older builds kept the list in the credential store, where Windows limits
        // each entry to about 2.5 KB. Move it to the file once.
        let raw = self.vault.get(CATALOGUE_ID).await.unwrap_or_default();
        let entries: Vec<CatalogueEntry> = serde_json::from_str(&raw).unwrap_or_default();
        if self.catalogue_path.is_some()
            && !entries.is_empty()
            && self.write_catalogue_file(&entries).await
        {
            self.vault.delete(CATALOGUE_ID).await;
            tracing::info!(
                services = entries.len(),
                "moved connected services list to its file"
            );
        }
        (entries, None)
    }

    /// Private settings (program environment or web headers) for one service.
    async fn read_settings(&self, id: &str) -> Vec<(String, String)> {
        self.read_secret("", id, SecretKind::Settings)
            .await
            .and_then(|raw| serde_json::from_str::<Vec<(String, String)>>(&raw).ok())
            .unwrap_or_default()
    }

    async fn store_settings(&mut self, id: &str, pairs: &[(String, String)]) {
        let key = secret_storage_id("", id, SecretKind::Settings);
        if pairs.is_empty() {
            self.vault.delete(&key).await;
            return;
        }
        if let Ok(encoded) = serde_json::to_string(pairs) {
            self.store_secret("", id, SecretKind::Settings, &encoded)
                .await;
        }
    }

    fn has_room(&self, id: &str) -> bool {
        self.services.len() < MAX_SERVICES || self.live(id).is_some()
    }

    /// Adds a program on this computer. It waits for the person's OK before it
    /// first runs. Returns whether it was added.
    async fn add_program(
        &mut self,
        name: &str,
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
        working_dir: Option<String>,
        enabled: bool,
    ) -> bool {
        // The program is started directly, so no shell turns `~/Documents` into
        // the person's Documents: it is written out here, and the card shows it.
        let home = self.home.as_deref().and_then(std::path::Path::to_str);
        let command = expand_home(command.trim(), home);
        let args: Vec<String> = args.iter().map(|arg| expand_home(arg, home)).collect();
        let working_dir = working_dir.map(|dir| expand_home(dir.trim(), home));
        if command.is_empty() {
            self.emit(McpEvent::Notice(ImportProblem::Empty.text().to_owned()))
                .await;
            return false;
        }
        let env: Vec<(String, String)> = env
            .into_iter()
            .map(|(name, value)| (name.trim().to_owned(), value))
            .filter(|(name, _)| env_name_allowed(name))
            .collect();
        let id = program_id_for(&command, &args);
        if !self.has_room(&id) {
            self.emit(McpEvent::Notice(FULL_TEXT.to_owned())).await;
            return false;
        }
        self.programs.remove(&id);
        self.store_settings(&id, &env).await;
        let display = if name.trim().is_empty() {
            name_for_program(&command, &args)
        } else {
            name.trim().to_owned()
        };
        let address = program_display(&command, &args);
        let transport = McpTransport::Program {
            command,
            args,
            env_names: env.iter().map(|(name, _)| name.clone()).collect(),
            working_dir: working_dir
                .map(|dir| dir.trim().to_owned())
                .filter(|dir| !dir.is_empty()),
        };
        self.services.retain(|live| live.service.id != id);
        self.services.push(Live::new(McpService {
            id: id.clone(),
            name: display,
            address,
            phase: if enabled {
                McpPhase::NeedsApproval
            } else {
                McpPhase::Saved
            },
            message: McpPhase::NeedsApproval.label().to_owned(),
            transport,
            enabled,
            ..McpService::default()
        }));
        tracing::info!(service_id = %id, "program added, waiting for approval");
        self.publish(&id).await;
        true
    }

    /// Adds a web address without connecting yet (pasted settings); a queued
    /// reconnect connects it.
    async fn add_web(
        &mut self,
        name: &str,
        address: &str,
        headers: Vec<(String, String)>,
        enabled: bool,
    ) -> Result<String, String> {
        let checked =
            check_service_address(address).map_err(|problem| problem.text().to_owned())?;
        let id = service_id_for(&checked.url);
        if !self.has_room(&id) {
            return Err(FULL_TEXT.to_owned());
        }
        let headers: Vec<(String, String)> = headers
            .into_iter()
            .filter(|(name, value)| header_allowed(name, value))
            .collect();
        self.store_settings(&id, &headers).await;
        let named_by_person = !name.trim().is_empty();
        // The same address again: what the person switched off and what they let
        // workflows do was said about this address, and pasting it says nothing else.
        let before = self
            .live(&id)
            .map(|live| live.service.clone())
            .unwrap_or_default();
        let mut live = Live::new(McpService {
            id: id.clone(),
            name: if named_by_person {
                name.trim().to_owned()
            } else {
                checked.host.clone()
            },
            address: checked.url.clone(),
            phase: McpPhase::Saved,
            message: McpPhase::Saved.label().to_owned(),
            enabled,
            header_names: headers.iter().map(|(name, _)| name.clone()).collect(),
            tools: before.tools,
            disabled_tools: before.disabled_tools,
            workflows: before.workflows,
            ..McpService::default()
        });
        live.named_by_person = named_by_person;
        live.headers = headers;
        self.cancel_connect(&id);
        self.services.retain(|existing| existing.service.id != id);
        self.services.push(live);
        self.publish(&id).await;
        Ok(id)
    }

    async fn import(&mut self, text: &str) {
        // Reading the settings may look at the disk (is this whole text one
        // program?), so it is done off the actor.
        let (pasted, home) = (text.to_owned(), self.home.clone());
        let parsed = tokio::task::spawn_blocking(move || {
            let is_file = |path: &str| std::path::Path::new(path).is_file();
            parse_server_settings_on(
                &pasted,
                &sovra_core::mcp::ImportHost {
                    os: sovra_core::terminal::HostOs::current(),
                    home: home.as_deref().and_then(std::path::Path::to_str),
                    is_file: &is_file,
                },
            )
        })
        .await
        .unwrap_or(Err(ImportProblem::NotUnderstood));
        let drafts = match parsed {
            Ok(drafts) => drafts,
            Err(problem) => {
                self.emit(McpEvent::Notice(problem.text().to_owned())).await;
                return;
            }
        };
        let mut added = 0_usize;
        let mut programs = 0_usize;
        let mut problems = Vec::new();
        for draft in drafts {
            match draft.setup {
                DraftSetup::Web { address, headers } => {
                    match self
                        .add_web(&draft.name, &address, headers, draft.enabled)
                        .await
                    {
                        Ok(id) => {
                            added += 1;
                            if draft.enabled {
                                self.queue(McpCommand::Reconnect { id });
                            }
                        }
                        Err(problem) => {
                            problems.push(format!("{}: {problem}", label_for(&draft.name)));
                        }
                    }
                }
                DraftSetup::Program {
                    command,
                    args,
                    env,
                    working_dir,
                } => {
                    if self
                        .add_program(&draft.name, command, args, env, working_dir, draft.enabled)
                        .await
                    {
                        added += 1;
                        programs += 1;
                    }
                }
            }
        }
        let mut notice = match added {
            0 => "Nothing was added.".to_owned(),
            1 => "Added 1 MCP server.".to_owned(),
            count => format!("Added {count} MCP servers."),
        };
        if programs > 0 {
            notice.push_str(" Programs wait for your OK before they run.");
        }
        for problem in problems.iter().take(3) {
            notice.push('\n');
            notice.push_str(problem);
        }
        tracing::info!(
            added,
            programs,
            problems = problems.len(),
            "imported services"
        );
        self.emit(McpEvent::Notice(notice)).await;
    }

    async fn set_up_database(&mut self, database: sovra_core::storage::local::LocalDatabase) {
        use sovra_core::storage::local::PROGRAM;
        if self.sample_program.is_none() || !database.available() {
            self.emit(McpEvent::Notice(
                "This database is unavailable on this computer.".into(),
            ))
            .await;
            return;
        }
        let id = database.service_id();
        if let Some(live) = self.live(&id) {
            let is_managed = matches!(&live.service.transport,
                McpTransport::Program { command, args, .. }
                if sovra_core::storage::local::LocalDatabase::from_program(command, args) == Some(database)
            );
            if !is_managed {
                self.emit(McpEvent::Notice("A saved MCP connection conflicts with this database. Remove that connection and try again.".into())).await;
            } else if !live.service.enabled
                || !matches!(
                    live.service.phase,
                    McpPhase::Connecting | McpPhase::Connected
                )
            {
                self.approve(&id).await;
            }
            return;
        }
        if self
            .add_program(
                database.name(),
                PROGRAM.into(),
                database.args(),
                Vec::new(),
                None,
                true,
            )
            .await
        {
            self.approve(&id).await;
        }
    }

    /// Adds the built-in sample and starts it. It is Sovra's own program, so it
    /// needs no review.
    async fn add_sample(&mut self) {
        let Some(program) = self.sample_program.clone() else {
            self.emit(McpEvent::Notice(
                "The sample server isn't available in this copy of Sovra.".to_owned(),
            ))
            .await;
            return;
        };
        let command = program.to_string_lossy().into_owned();
        let args = vec![SAMPLE_SERVER_FLAG.to_owned()];
        let id = program_id_for(&command, &args);
        if !self
            .add_program(
                sample::SAMPLE_SERVER_NAME,
                command,
                args,
                Vec::new(),
                None,
                true,
            )
            .await
        {
            return;
        }
        self.emit(McpEvent::Notice(
            "Added the sample MCP server. Now ask Sovra in chat to “roll a dice” or “make a picnic checklist”."
                .to_owned(),
        ))
        .await;
        self.approve(&id).await;
    }

    async fn add_raspberry_pi(&mut self, setup: &sovra_core::raspberry_pi::PiSetup) {
        let (board, args) = match setup
            .validate()
            .and_then(|board| setup.arguments().map(|args| (board, args)))
        {
            Ok(value) => value,
            Err(problem) => {
                self.emit(McpEvent::Notice(problem)).await;
                return;
            }
        };
        let Some(program) = self.sample_program.clone() else {
            self.emit(McpEvent::Notice(
                "Raspberry Pi plugins aren't available in this copy of Sovra.".into(),
            ))
            .await;
            return;
        };
        let command = program.to_string_lossy().into_owned();
        let id = program_id_for(&command, &args);
        if self.live(&id).is_some() {
            self.emit(McpEvent::Notice("This Pi plugin is already in your list. Its tool choices and pause setting have been kept.".into())).await;
            return;
        }
        let name = if setup.host.is_empty() {
            board.name.to_owned()
        } else {
            format!("{} · {}", board.name, setup.host)
        };
        if self
            .add_program(&name, command, args, Vec::new(), None, true)
            .await
        {
            // This is the bundled server, with validated data arguments and no
            // user-supplied code. Device IO requires a connection, health or project request.
            self.approve(&id).await;
            self.emit(McpEvent::Notice(format!("Added {}. Setup and project help are ready when the plugin starts. A device check is separate; adding a plugin does not connect your Pi.", board.name))).await;
        }
    }

    async fn approve(&mut self, id: &str) {
        let settings = self.read_settings(id).await;
        let Some(live) = self.live_mut(id) else {
            return;
        };
        let Some(fingerprint) = fingerprint_of(&live.service.transport, &settings) else {
            return;
        };
        live.approved = Some(fingerprint);
        live.service.enabled = true;
        tracing::info!(service_id = %id, "program approved");
        self.start_program(id).await;
    }

    async fn start_program(&mut self, id: &str) {
        let Some(live) = self.live(id) else {
            return;
        };
        let McpTransport::Program {
            command,
            args,
            working_dir,
            ..
        } = live.service.transport.clone()
        else {
            return;
        };
        let approved = live.approved.clone();
        let transport = live.service.transport.clone();
        // The approval covers the private settings' values too: they decide what
        // runs as much as the command does.
        let private_env = self.read_settings(id).await;
        if approved.is_none() || approved != fingerprint_of(&transport, &private_env) {
            self.mark(id, McpPhase::NeedsApproval, McpPhase::NeedsApproval.label())
                .await;
            return;
        }
        self.programs.remove(id);
        self.mark(id, McpPhase::Connecting, "Starting…").await;
        let Some(updates) = self.inbox.upgrade() else {
            return;
        };
        let managed_database =
            sovra_core::storage::local::LocalDatabase::from_program(&command, &args);
        let command = if managed_database.is_some() {
            let Some(program) = self.sample_program.as_ref().and_then(|path| path.to_str()) else {
                self.mark(
                    id,
                    McpPhase::Failed,
                    "The built-in database tools are unavailable in this copy of Sovra.",
                )
                .await;
                return;
            };
            program.to_owned()
        } else {
            command
        };
        let spec = programs::ProgramSpec {
            id: id.to_owned(),
            generation: self.generation(),
            program: command,
            args,
            private_env: if managed_database.is_some() {
                Vec::new()
            } else {
                private_env
            },
            working_dir: if managed_database.is_some() {
                None
            } else {
                working_dir
            },
            environment: if managed_database.is_some() {
                None
            } else {
                self.environment.clone()
            },
            startup_timeout: managed_database.map(|_| Duration::from_mins(20)),
        };
        let handle = programs::start(spec, updates, &self.handle);
        self.programs.insert(id.to_owned(), handle);
    }

    async fn program_update(&mut self, update: programs::ProgramUpdate) {
        match update {
            programs::ProgramUpdate::Connected {
                id,
                generation,
                server_name,
                tools,
                left_out,
            } => {
                if self.program_is_current(&id, generation) {
                    self.store_catalogue(&id, PROTOCOL_MODERN, None, server_name, tools)
                        .await;
                    self.note_left_out(&id, &left_out).await;
                }
            }
            programs::ProgramUpdate::Stopped {
                id,
                generation,
                detail,
            } => {
                // Last words from a program that was already replaced must not
                // stop the one running now.
                if !self.program_is_current(&id, generation) {
                    return;
                }
                self.programs.remove(&id);
                if self.live(&id).is_some_and(|live| live.service.enabled) {
                    self.mark(&id, McpPhase::Failed, &detail).await;
                }
            }
        }
    }

    fn program_is_current(&self, id: &str, generation: u64) -> bool {
        self.programs
            .get(id)
            .is_some_and(|program| program.generation == generation)
    }

    fn generation(&mut self) -> u64 {
        let generation = self.next_generation;
        self.next_generation = self.next_generation.saturating_add(1);
        generation
    }

    /// Says which of a service's tools Sovra did not keep.
    async fn note_left_out(&mut self, id: &str, left_out: &[String]) {
        let Some(name) = self.live(id).map(|live| live.service.name.clone()) else {
            return;
        };
        if let Some(text) = left_out_notice(&name, left_out) {
            self.emit(McpEvent::Notice(text)).await;
        }
    }

    async fn set_enabled(&mut self, id: &str, enabled: bool) {
        let Some(live) = self.live_mut(id) else {
            return;
        };
        if live.service.enabled == enabled {
            return;
        }
        live.service.enabled = enabled;
        if enabled {
            tracing::info!(service_id = %id, "service resumed");
            self.reconnect(id).await;
            return;
        }
        live.service.phase = McpPhase::Saved;
        sovra_core::mcp::PAUSED_LABEL.clone_into(&mut live.service.message);
        live.session = None;
        self.programs.remove(id);
        if let Some((_, listener)) = self.listeners.remove(id) {
            listener.abort();
        }
        self.cancel_connect(id);
        tracing::info!(service_id = %id, "service paused");
        self.publish(id).await;
        self.go_on(id).await;
    }

    async fn set_tool_enabled(&mut self, id: &str, tool: String, enabled: bool) {
        let Some(live) = self.live_mut(id) else {
            return;
        };
        live.service.disabled_tools.retain(|name| *name != tool);
        if !enabled {
            live.service.disabled_tools.push(tool);
            live.service.disabled_tools.sort();
        }
        self.publish(id).await;
    }

    async fn rename(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let Some(live) = self.live_mut(id) else {
            return;
        };
        name.clone_into(&mut live.service.name);
        live.named_by_person = true;
        self.publish(id).await;
    }

    /// Connects again with what is saved: restarts a program, or retries a web
    /// address with its saved sign-in or secret.
    async fn reconnect(&mut self, id: &str) {
        let Some(live) = self.live(id) else {
            return;
        };
        if !live.service.enabled {
            return;
        }
        if live.service.transport.is_program() {
            self.start_program(id).await;
            return;
        }
        // Nobody asked just now (the app is starting, or a service was resumed):
        // a service that wants a sign-in shows its button and opens no page.
        self.set_interactive(id, false);
        if !self
            .local_service_ready(id, sovra_core::plugins::StartIntent::Automatic, true)
            .await
        {
            return;
        }
        self.open_saved(id).await;
    }

    /// Continues a saved web connection once any host it needs is up.
    async fn open_saved(&mut self, id: &str) {
        self.mark(id, McpPhase::Connecting, McpPhase::Connecting.label())
            .await;
        let bearer = self.saved_bearer(id).await;
        let authorized = bearer.is_some();
        if !self.renewing.contains_key(id) && self.note_access(id).await && !authorized {
            // The means to renew were saved and the access was not.
            self.renew(id).await;
        }
        if self.connect_once_renewed(id).await {
            return;
        }
        self.establish(id, bearer, authorized, false);
    }

    /// Whether the connection has to wait for a renewal, which then goes on with it.
    async fn connect_once_renewed(&mut self, id: &str) -> bool {
        if !self.waits_for_renewal(id).await {
            return false;
        }
        if let Some(renewing) = self.renewing.get_mut(id) {
            renewing.connect = true;
        }
        true
    }

    /// The person pressed Start for a host they already added. Starting an
    /// installed program does not ask again. A missing program is not installed.
    async fn start_requested_host(&mut self, address: String) {
        let Some(id) = self.id_for_address(&address) else {
            return;
        };
        if self
            .local_service_ready(&id, sovra_core::plugins::StartIntent::Person, true)
            .await
        {
            self.open_saved(&id).await;
        }
    }

    fn id_for_address(&self, address: &str) -> Option<String> {
        let wanted = check_service_address(address).ok()?;
        self.services.iter().find_map(|live| {
            check_service_address(&live.service.address)
                .ok()
                .filter(|checked| checked.url == wanted.url)
                .map(|_| live.service.id.clone())
        })
    }

    /// Queue host startup and service probes through the normal cancellable
    /// connection task, so pausing or removing a service remains responsive.
    async fn local_service_ready(
        &mut self,
        id: &str,
        intent: sovra_core::plugins::StartIntent,
        resume_saved: bool,
    ) -> bool {
        let Some(live) = self.live(id) else {
            return false;
        };
        if !live.service.enabled {
            return false;
        }
        let Some((connection, host)) =
            sovra_core::plugins::official_local_host(&live.service.address)
        else {
            return true;
        };
        let http = self.http.clone();
        let home = self.home.clone();
        let service_root = self
            .catalogue_path
            .as_ref()
            .and_then(|path| path.parent())
            .map(|path| path.join("local-services"));
        self.mark(
            id,
            McpPhase::Connecting,
            &format!(
                "Starting {} on this computer. The first download can take several minutes…",
                connection.name
            ),
        )
        .await;
        self.queue_local_check(id, connection.address, resume_saved, async move {
            crate::local_host::prepare(
                &http,
                host,
                connection.address,
                intent,
                home.as_deref(),
                service_root.as_deref(),
            )
            .await
        });
        false
    }

    fn queue_local_check(
        &mut self,
        id: &str,
        address: &'static str,
        resume_saved: bool,
        work: impl Future<
            Output = Result<
                (
                    sovra_core::plugins::HostProbe,
                    sovra_core::plugins::ServiceProbe,
                ),
                String,
            >,
        > + Send
        + 'static,
    ) {
        self.connect_step(id, async move {
            let (host, service) = match work.await {
                Ok(probes) => probes,
                Err(message) => return Step::LocalFailed(message),
            };
            Step::LocalChecked {
                address,
                host,
                service,
                resume_saved,
            }
        });
    }

    async fn note_local(
        &mut self,
        address: &str,
        host: sovra_core::plugins::HostProbe,
        service: sovra_core::plugins::ServiceProbe,
    ) {
        let report = sovra_core::plugins::LocalServiceReport {
            address: address.to_owned(),
            host,
            service,
        };
        if let Some(existing) = self
            .local_reports
            .iter_mut()
            .find(|item| item.address == report.address)
        {
            *existing = report.clone();
        } else {
            self.local_reports.push(report.clone());
        }
        self.emit(McpEvent::LocalService(report)).await;
    }

    fn set_interactive(&mut self, id: &str, interactive: bool) {
        if let Some(live) = self.live_mut(id) {
            live.interactive = interactive;
        }
    }

    async fn saved_bearer(&mut self, id: &str) -> Option<String> {
        let live = self.live(id)?;
        let (issuer, address) = (live.issuer.clone(), live.service.address.clone());
        if !issuer.is_empty() {
            return self
                .read_secret(&issuer, &address, SecretKind::Access)
                .await;
        }
        let secret = self.read_secret("", &address, SecretKind::Static).await;
        if secret.is_some()
            && let Some(live) = self.live_mut(id)
        {
            live.uses_static = true;
        }
        secret
    }

    async fn connect(&mut self, name: String, address: String, secret: Option<String>) {
        let checked = match check_service_address(&address) {
            Ok(checked) => checked,
            Err(problem) => {
                self.emit(McpEvent::Notice(problem.text().to_owned())).await;
                return;
            }
        };
        let id = service_id_for(&checked.url);
        if !self.has_room(&id) {
            self.emit(McpEvent::Notice(FULL_TEXT.to_owned())).await;
            return;
        }
        self.programs.remove(&id);
        self.cancel_connect(&id);
        if let Some(secret) = secret
            .as_deref()
            .map(str::trim)
            .filter(|secret| !secret.is_empty())
        {
            self.store_secret("", &checked.url, SecretKind::Static, secret)
                .await;
        }
        let named_by_person = !name.trim().is_empty();
        let display = if named_by_person {
            name.trim().to_owned()
        } else {
            checked.host.clone()
        };
        // Reconnecting through the form keeps the person's tool switches, what they let
        // workflows do and the headers that came with pasted settings. Another address
        // is another service, so none of it goes along.
        let (before, headers) = self
            .live(&id)
            .map(|live| (live.service.clone(), live.headers.clone()))
            .unwrap_or_default();
        self.services.retain(|live| live.service.id != id);
        let mut live = Live::new(McpService {
            id: id.clone(),
            name: display,
            address: checked.url.clone(),
            phase: McpPhase::Connecting,
            message: McpPhase::Connecting.label().to_owned(),
            tools: before.tools,
            disabled_tools: before.disabled_tools,
            header_names: before.header_names,
            workflows: before.workflows,
            ..McpService::default()
        });
        live.named_by_person = named_by_person;
        live.headers = headers;
        live.interactive = true;
        self.services.push(live);
        self.publish(&id).await;
        tracing::info!(service_id = %id, "connecting service");
        // A local service is not connected until its host is up and it answers.
        // Starting an already installed host does not ask again.
        if !self
            .local_service_ready(&id, sovra_core::plugins::StartIntent::Automatic, false)
            .await
        {
            return;
        }
        self.establish(&id, None, false, false);
    }

    /// Hands one request of a connection to a task of its own. Its answer comes
    /// back as [`Input::Connected`]; a newer step for the same service, a pause
    /// or a removal cancels it.
    fn connect_step(&mut self, id: &str, work: impl Future<Output = Step> + Send + 'static) {
        let Some(inbox) = self.inbox.upgrade() else {
            return;
        };
        let generation = self.generation();
        let service = id.to_owned();
        let task = self.handle.spawn(async move {
            let step = Box::new(work.await);
            let _ = inbox
                .send(Input::Connected {
                    id: service,
                    generation,
                    step,
                })
                .await;
        });
        if let Some((_, previous)) = self.connects.insert(id.to_owned(), (generation, task)) {
            previous.abort();
        }
    }

    fn cancel_connect(&mut self, id: &str) {
        if let Some((_, connecting)) = self.connects.remove(id) {
            connecting.abort();
        }
    }

    /// Carries a connection on from the answer its last request got.
    async fn connected(&mut self, id: String, generation: u64, step: Step) {
        if self
            .connects
            .get(&id)
            .is_none_or(|(current, _)| *current != generation)
        {
            return;
        }
        self.connects.remove(&id);
        if self.live(&id).is_none_or(|live| !live.service.enabled) {
            return;
        }
        match step {
            Step::LocalFailed(message) => self.mark(&id, McpPhase::Failed, &message).await,
            Step::LocalChecked {
                address,
                host,
                service,
                resume_saved,
            } => {
                let Some((_, local_host)) = sovra_core::plugins::official_local_host(address)
                else {
                    return;
                };
                self.note_local(address, host, service).await;
                let decision = sovra_core::plugins::local_readiness(&local_host, host, service);
                if !decision.ready {
                    self.mark(&id, McpPhase::Saved, &decision.words).await;
                } else if resume_saved {
                    self.open_saved(&id).await;
                } else {
                    self.establish(&id, None, false, false);
                }
            }
            Step::Greeted {
                requested,
                reply,
                bearer,
                authorized,
                retried,
            } => {
                self.greeted(&id, requested, reply, bearer, authorized, retried)
                    .await;
            }
            Step::SignInFound(Err(failure)) | Step::Registered(Err(failure)) => {
                self.fail(&id, failure).await;
            }
            Step::SignInFound(Ok(None)) => self.use_static_secret(&id).await,
            Step::SignInFound(Ok(Some(server))) => {
                if let Some(live) = self.live_mut(&id) {
                    live.issuer.clone_from(&server.issuer);
                    live.auth = Some(server);
                }
                self.continue_registration(&id).await;
            }
            Step::Registered(Ok(registration)) => self.registered(&id, registration).await,
            Step::Exchanged {
                signed_in,
                issuer,
                resource,
            } => self.exchanged(&id, signed_in, issuer, resource).await,
            Step::Listed {
                protocol,
                session,
                server_name,
                request_id,
                reply,
            } => {
                self.listed(&id, protocol, session, server_name, request_id, reply)
                    .await;
            }
        }
    }

    fn wire(&self, id: &str) -> Option<Wire> {
        let address = self.address_of(id)?;
        Some(Wire {
            http: self.http.clone(),
            headers: self.headers_for(&address),
            address,
        })
    }

    /// Starts (or starts again) the conversation with a service.
    fn establish(&mut self, id: &str, bearer: Option<String>, authorized: bool, retried: bool) {
        self.greet(id, PROTOCOL_MODERN, bearer, authorized, retried);
    }

    fn greet(
        &mut self,
        id: &str,
        requested: &'static str,
        bearer: Option<String>,
        authorized: bool,
        retried: bool,
    ) {
        let Some(wire) = self.wire(id) else {
            return;
        };
        let request_id = self.rpc_id();
        let body = if requested == PROTOCOL_MODERN {
            tools_list_request(request_id, requested)
        } else {
            initialize_request(request_id, requested)
        };
        self.connect_step(id, async move {
            let reply = wire.post(requested, None, bearer.as_deref(), &body).await;
            Step::Greeted {
                requested,
                reply,
                bearer,
                authorized,
                retried,
            }
        });
    }

    async fn greeted(
        &mut self,
        id: &str,
        requested: &'static str,
        reply: Result<Reply, ConnectFailure>,
        bearer: Option<String>,
        authorized: bool,
        retried: bool,
    ) {
        let reply = match reply {
            Ok(reply) => reply,
            Err(failure) => return self.fail(id, failure).await,
        };
        if reply.status == 401 {
            if authorized {
                self.access_refused(id).await;
            } else {
                self.authenticate(id, reply.www_authenticate);
            }
            return;
        }
        let outcome = interpret_initialize(requested, reply.status, &reply.body);
        match outcome {
            InitializeOutcome::Modern {
                name,
                tools: Some(tools),
            } => {
                self.store_catalogue(id, PROTOCOL_MODERN, None, name, tools)
                    .await;
                // This reply already held the tool list: say what was left out
                // of it, as the later list does.
                self.note_left_out(id, &first_reply_left_out(&reply.body))
                    .await;
            }
            InitializeOutcome::Modern { name, tools: None } => {
                self.finish(id, PROTOCOL_MODERN, None, bearer, name);
            }
            InitializeOutcome::Legacy { name } => {
                self.finish(id, PROTOCOL_LEGACY, reply.session, bearer, name);
            }
            InitializeOutcome::Retry if requested == PROTOCOL_MODERN && !retried => {
                self.establish(id, bearer, authorized, true);
            }
            InitializeOutcome::FallBack if requested == PROTOCOL_MODERN => {
                self.greet(id, PROTOCOL_LEGACY, bearer, authorized, true);
            }
            InitializeOutcome::FallBack | InitializeOutcome::Retry | InitializeOutcome::Failed => {
                self.fail(id, ConnectFailure::Unreachable).await;
            }
        }
    }

    /// The service refused the saved access while Sovra was connecting. It is renewed
    /// once; when that cannot be done, the person is asked.
    async fn access_refused(&mut self, id: &str) {
        if self.live(id).is_some_and(|live| live.uses_static) {
            self.fail(id, ConnectFailure::NeedsSecret).await;
            return;
        }
        match self.renew(id).await {
            CanRenew::UnderWay => {
                if let Some(renewing) = self.renewing.get_mut(id) {
                    renewing.connect = true;
                }
            }
            // The sign-in may still be good, so the person is not sent to sign in.
            CanRenew::NotNow => self.fail(id, ConnectFailure::Unreachable).await,
            CanRenew::No => {
                self.mark(id, McpPhase::NeedsSignIn, ConnectFailure::SignIn.text())
                    .await;
            }
        }
    }

    /// Asks the service where to sign in (see [`find_sign_in`]).
    fn authenticate(&mut self, id: &str, www_authenticate: String) {
        let Some(address) = self.address_of(id) else {
            return;
        };
        let (http, service) = (self.http.clone(), id.to_owned());
        self.connect_step(id, async move {
            Step::SignInFound(find_sign_in(&http, &service, &address, &www_authenticate).await)
        });
    }

    async fn use_static_secret(&mut self, id: &str) {
        let Some(address) = self.address_of(id) else {
            return;
        };
        if let Some(secret) = self.read_secret("", &address, SecretKind::Static).await {
            if let Some(live) = self.live_mut(id) {
                live.uses_static = true;
                live.issuer.clear();
            }
            self.establish(id, Some(secret), true, false);
            return;
        }
        self.mark(id, McpPhase::Failed, ConnectFailure::NeedsSecret.text())
            .await;
    }

    async fn continue_registration(&mut self, id: &str) {
        let Some(server) = self.auth_of(id) else {
            self.fail(id, ConnectFailure::SignIn).await;
            return;
        };
        let saved = self
            .read_secret(&server.issuer, "", SecretKind::Client)
            .await
            .and_then(|raw| serde_json::from_str::<SavedClient>(&raw).ok())
            // Known without the right to renew: Sovra introduces itself once more, or
            // the person would have to sign in every hour.
            .filter(|client| !client.should_ask_to_renew(&server));
        let metadata = self
            .read_secret(&server.issuer, "", SecretKind::Metadata)
            .await;
        let choice = choose_registration(&RegistrationOffer {
            saved_client_id: saved.as_ref().map(|client| client.client_id.as_str()),
            metadata_url: metadata.as_deref(),
            server_supports_metadata: server.supports_client_metadata,
            registration_endpoint: server.registration_endpoint.as_deref(),
        });
        let asked_for = self.live(id).is_some_and(|live| live.interactive);
        if !asked_for && choice != RegistrationChoice::AskPerson {
            // Registering and opening a sign-in page wait for the Sign in button.
            self.mark(id, McpPhase::NeedsSignIn, ConnectFailure::SignIn.text())
                .await;
            return;
        }
        match choice {
            RegistrationChoice::AskPerson => {
                self.mark(
                    id,
                    McpPhase::NeedsClientDetails,
                    ConnectFailure::NeedsClientDetails.text(),
                )
                .await;
            }
            RegistrationChoice::Saved { client_id } => {
                let client = saved.unwrap_or_else(|| SavedClient::named(client_id));
                self.begin_sign_in(id, client).await;
            }
            RegistrationChoice::ClientMetadata { url } => {
                self.begin_sign_in(id, SavedClient::named(url)).await;
            }
            RegistrationChoice::Dynamic { endpoint } => {
                self.register_dynamically(id, endpoint, server.offers_renewal)
                    .await;
            }
        }
    }

    async fn register_dynamically(&mut self, id: &str, endpoint: String, renews: bool) {
        let Some(service) = self.address_of(id) else {
            return self.fail(id, ConnectFailure::SignIn).await;
        };
        if endpoints::check_sign_in_url(&endpoint, &service).is_none() {
            return self.fail(id, ConnectFailure::SignIn).await;
        }
        let http = self.http.clone();
        self.connect_step(id, async move {
            Step::Registered(register(&http, &service, &endpoint, renews).await)
        });
    }

    async fn registered(&mut self, id: &str, registration: Registration) {
        let Registration {
            listener,
            port,
            renews,
            reply,
        } = registration;
        let issuer = self.issuer_of(id).unwrap_or_default();
        let Some(client) = registered_client(reply.status, &reply.body, port, renews) else {
            // Refused, but this service still knows Sovra from before.
            let known = self.read_secret(&issuer, "", SecretKind::Client).await;
            if let Some(known) =
                known.and_then(|raw| serde_json::from_str::<SavedClient>(&raw).ok())
            {
                drop(listener);
                match sign_in_door(known.port).await {
                    Ok((listener, port)) => self.finish_sign_in(id, listener, port, known).await,
                    Err(failure) => self.fail(id, failure).await,
                }
                return;
            }
            self.mark(
                id,
                McpPhase::NeedsClientDetails,
                ConnectFailure::NeedsClientDetails.text(),
            )
            .await;
            return;
        };
        if !issuer.is_empty() {
            self.store_client(&issuer, &client).await;
        }
        self.finish_sign_in(id, listener, port, client).await;
    }

    /// Opens the sign-in page of a service that knows Sovra already.
    async fn begin_sign_in(&mut self, id: &str, client: SavedClient) {
        // A page opened before may still be waited for, at the very way back this one needs.
        if let Some((_, previous)) = self.listeners.remove(id) {
            previous.abort();
            let _ = previous.await;
        }
        let Ok((listener, port)) = sign_in_door(client.port).await else {
            return self.fail(id, ConnectFailure::SignIn).await;
        };
        if client.port.is_some_and(|known| known != port)
            && let Some(server) = self.auth_of(id)
            && let Some(endpoint) = server.registration_endpoint
        {
            // Something else took that way back, and many services accept no other than
            // the one they were told. So this one is told the new one.
            drop(listener);
            return self
                .register_dynamically(id, endpoint, server.offers_renewal)
                .await;
        }
        self.finish_sign_in(id, listener, port, client).await;
    }

    async fn finish_sign_in(
        &mut self,
        id: &str,
        listener: TcpListener,
        port: u16,
        client: SavedClient,
    ) {
        let redirect = way_back(port);
        let Some(server) = self.auth_of(id) else {
            return self.fail(id, ConnectFailure::SignIn).await;
        };
        let Some(resource) = self.address_of(id) else {
            return;
        };
        let proof = SignInProof::generate();
        let challenge = s256_challenge(proof.verifier());
        // Resolve a host name before the browser sees it. The page opens only
        // when every answer is an address this service is allowed to use.
        let answers = if let Some(name) =
            endpoints::public_dns_name(&server.authorization_endpoint, &resource)
        {
            resolve_sign_in_host(&name).await
        } else {
            None
        };
        let Some(mut authorize) = endpoints::page_for_browser(
            &server.authorization_endpoint,
            &resource,
            answers.as_deref(),
        ) else {
            return self.fail(id, ConnectFailure::SignIn).await;
        };
        {
            let mut pairs = authorize.query_pairs_mut();
            pairs.append_pair("response_type", "code");
            pairs.append_pair("client_id", &client.client_id);
            pairs.append_pair("redirect_uri", &redirect);
            pairs.append_pair("code_challenge", &challenge);
            pairs.append_pair("code_challenge_method", "S256");
            pairs.append_pair("state", proof.state());
            pairs.append_pair("resource", &resource);
        }
        let auth_url = authorize.to_string();
        self.mark(id, McpPhase::NeedsSignIn, SIGN_IN_PAGE_IS_OPEN)
            .await;
        self.emit(McpEvent::OpenSignIn {
            service_id: id.to_owned(),
            url: auth_url.clone(),
        })
        .await;
        let Some(inbox) = self.inbox.upgrade() else {
            return;
        };
        let expected_state = proof.state().to_owned();
        let pending = Box::new(PendingSignIn {
            server,
            client,
            redirect,
            resource,
            proof,
        });
        let http = self.http.clone();
        let service_id = id.to_owned();
        let generation = self.generation();
        // Wait in a task of its own: the browser can take minutes, and other
        // services must keep working meanwhile.
        let waiter = self.handle.spawn(async move {
            // A service that redirects straight back (no page to show) finishes at once.
            let driven = get_reply(&http, &pending.resource, &auth_url)
                .await
                .ok()
                .and_then(|reply| {
                    callback_from_redirect(reply.location.as_deref(), &pending.redirect)
                });
            let outcome = match driven {
                Some(callback) => Ok(callback),
                None => tokio::time::timeout(
                    SIGN_IN_TIMEOUT,
                    wait_for_sign_in(listener, expected_state),
                )
                .await
                .unwrap_or(Err(ConnectFailure::SignIn)),
            };
            let _ = inbox
                .send(Input::SignedIn {
                    id: service_id,
                    generation,
                    pending,
                    outcome,
                })
                .await;
        });
        if let Some((_, previous)) = self.listeners.insert(id.to_owned(), (generation, waiter)) {
            previous.abort();
        }
    }

    async fn complete_sign_in(
        &mut self,
        id: String,
        generation: u64,
        pending: PendingSignIn,
        outcome: Result<SignInCallback, ConnectFailure>,
    ) {
        // An answer from a wait that was replaced or cancelled is not this one's.
        if self
            .listeners
            .get(&id)
            .is_none_or(|(current, _)| *current != generation)
        {
            return;
        }
        self.listeners.remove(&id);
        if self.live(&id).is_none_or(|live| !live.service.enabled) {
            return;
        }
        let callback = match outcome {
            Ok(callback) => callback,
            Err(failure) => return self.fail(&id, failure).await,
        };
        let issuer = pending.server.issuer.clone();
        if !constant_time_str_eq(&callback.state, pending.proof.state())
            || !authorization_issuer_ok(&issuer, callback.issuer.as_deref())
        {
            return self.fail(&id, ConnectFailure::SignInMismatch).await;
        }
        let resource = pending.resource.clone();
        let http = self.http.clone();
        self.connect_step(&id, async move {
            let signed_in = exchange_code(&http, &pending, &callback).await;
            Step::Exchanged {
                signed_in,
                issuer,
                resource,
            }
        });
    }

    async fn exchanged(
        &mut self,
        id: &str,
        signed_in: Option<(Grant, Option<Renewal>)>,
        issuer: String,
        resource: String,
    ) {
        let Some((grant, renewal)) = signed_in else {
            return self.fail(id, ConnectFailure::SignIn).await;
        };
        // A renewal of the sign-in before this one has nothing to say any more.
        self.renewing.remove(id);
        if !self
            .keep_grant(&issuer, &resource, &grant, renewal.as_ref())
            .await
        {
            self.emit(McpEvent::Notice(SIGN_IN_NOT_SAVED_TEXT.to_owned()))
                .await;
        }
        self.access_changed(id, renewal.as_ref(), true);
        if let Some(live) = self.live_mut(id) {
            live.issuer.clone_from(&issuer);
            live.uses_static = false;
        }
        self.establish(id, Some(grant.access), true, false);
    }

    /// Tells the service the greeting is done and asks for its tools.
    fn finish(
        &mut self,
        id: &str,
        protocol: &'static str,
        session: Option<String>,
        bearer: Option<String>,
        server_name: Option<String>,
    ) {
        let Some(wire) = self.wire(id) else {
            return;
        };
        let request_id = self.rpc_id();
        self.connect_step(id, async move {
            let reply = {
                let session_header = (protocol == PROTOCOL_LEGACY)
                    .then_some(session.as_deref())
                    .flatten();
                let bearer = bearer.as_deref();
                let _ = wire
                    .post(
                        protocol,
                        session_header,
                        bearer,
                        &initialized_notification(),
                    )
                    .await;
                let body = tools_list_request(request_id, protocol);
                wire.post(protocol, session_header, bearer, &body).await
            };
            Step::Listed {
                protocol,
                session,
                server_name,
                request_id,
                reply,
            }
        });
    }

    async fn listed(
        &mut self,
        id: &str,
        protocol: &'static str,
        session: Option<String>,
        server_name: Option<String>,
        request_id: u64,
        reply: Result<Reply, ConnectFailure>,
    ) {
        let listed = match reply {
            Ok(reply) => reply,
            Err(failure) => return self.fail(id, failure).await,
        };
        if listed.status == 401 {
            return self.access_refused(id).await;
        }
        let parsed = reply_json(&listed.body, request_id);
        let Some(result) = parsed.as_ref().and_then(rpc_result) else {
            return self.fail(id, ConnectFailure::Unreachable).await;
        };
        let list = parse_tool_list_bounded(result);
        self.store_catalogue(id, protocol, session, server_name, list.tools)
            .await;
        self.note_left_out(id, &list.left_out).await;
    }

    async fn store_catalogue(
        &mut self,
        id: &str,
        protocol: &str,
        session: Option<String>,
        server_name: Option<String>,
        tools: Vec<sovra_core::mcp::McpToolInfo>,
    ) {
        let offers_the_same = self
            .live(id)
            .is_some_and(|live| live.service.tools == tools);
        let Some(service) = self.connected_service(id, protocol, session, server_name, tools)
        else {
            return;
        };
        let tool_count = service.tools.len();
        self.sync_board();
        self.save_catalogue().await;
        if !offers_the_same {
            self.save_offered().await;
        }
        tracing::info!(service_id = %id, tools = tool_count, "service connected");
        self.emit(McpEvent::Upsert(service)).await;
        // Calls that found the old session gone are made again on the new one.
        self.go_on(id).await;
    }

    /// Keeps something until this service has been put right. Too many at once are
    /// answered as if it could not be.
    fn wait(&mut self, id: &str, what: Waiting) {
        let waiting = self.waiting.entry(id.to_owned()).or_default();
        waiting.retain(|earlier| !earlier.is_over());
        if waiting.len() < MAX_PARKED_CALLS {
            waiting.push(what);
            return;
        }
        match what {
            Waiting::Call { reply, .. } => {
                if let Some(reply) = reply {
                    let _ = reply.send(Err(TOOL_FAILED_TEXT.to_owned()));
                }
            }
            Waiting::Request { reply, .. } => {
                let _ = reply.send(Err(TOOL_FAILED_TEXT.to_owned()));
            }
            Waiting::Ready(reply) => {
                let _ = reply.send(Err(Away::Unreachable));
            }
        }
    }

    /// Goes on with whatever waited for this service, once each: on the connection
    /// there is now, or answered that there is none.
    async fn go_on(&mut self, id: &str) {
        for waiting in self.waiting.remove(id).unwrap_or_default() {
            self.go_on_with(id, waiting).await;
        }
    }

    async fn go_on_with(&mut self, id: &str, waiting: Waiting) {
        match waiting {
            Waiting::Call {
                request,
                reply,
                retried,
            } => self.perform_call(request, reply, retried).await,
            Waiting::Request {
                request,
                reply,
                retried,
            } => self.perform_request(request, reply, retried).await,
            Waiting::Ready(reply) => self.ready(id, reply).await,
        }
    }

    fn connected_service(
        &mut self,
        id: &str,
        protocol: &str,
        session: Option<String>,
        server_name: Option<String>,
        tools: Vec<sovra_core::mcp::McpToolInfo>,
    ) -> Option<McpService> {
        let live = self.live_mut(id)?;
        if !live.named_by_person
            && let Some(name) = server_name.filter(|name| !name.is_empty())
        {
            live.service.name = name;
        }
        protocol.clone_into(&mut live.protocol);
        live.session = if protocol == PROTOCOL_LEGACY {
            session
        } else {
            None
        };
        live.service.tools = tools;
        live.service.first_workflow_access();
        live.service.phase = McpPhase::Connected;
        live.access.untried = false;
        "Connected.".clone_into(&mut live.service.message);
        Some(live.service.clone())
    }

    async fn submit_client(
        &mut self,
        id: String,
        client_id: String,
        client_secret: Option<String>,
    ) {
        let client_id = client_id.trim().to_owned();
        if client_id.is_empty() {
            self.mark(
                &id,
                McpPhase::NeedsClientDetails,
                ConnectFailure::NeedsClientDetails.text(),
            )
            .await;
            return;
        }
        let Some(issuer) = self.issuer_of(&id) else {
            self.fail(&id, ConnectFailure::NeedsClientDetails).await;
            return;
        };
        let client = SavedClient {
            client_secret: client_secret
                .as_deref()
                .map(str::trim)
                .filter(|secret| !secret.is_empty())
                .map(str::to_owned),
            by_person: true,
            ..SavedClient::named(client_id)
        };
        self.store_client(&issuer, &client).await;
        self.set_interactive(&id, true);
        self.begin_sign_in(&id, client).await;
    }

    async fn sign_in(&mut self, id: String) {
        self.set_interactive(&id, true);
        if self.auth_of(&id).is_none() {
            self.establish(&id, None, false, false);
            return;
        }
        if let Some((_, page)) = self.listeners.remove(&id) {
            page.abort();
            let _ = page.await;
            if self.introduce_again(&id).await {
                return;
            }
        }
        self.continue_registration(&id).await;
    }

    /// The person pressed Sign in again while a sign-in page was open, so that page did
    /// not help. The service may have forgotten Sovra, which only its page says: Sovra
    /// introduces itself anew where it did so by itself before. A service that refuses
    /// that still gets the introduction it had.
    async fn introduce_again(&mut self, id: &str) -> bool {
        let Some(server) = self.auth_of(id) else {
            return false;
        };
        let Some(endpoint) = server.registration_endpoint else {
            return false;
        };
        let by_itself = self
            .read_secret(&server.issuer, "", SecretKind::Client)
            .await
            .and_then(|raw| serde_json::from_str::<SavedClient>(&raw).ok())
            .is_some_and(|client| !client.by_person);
        if by_itself {
            self.register_dynamically(id, endpoint, server.offers_renewal)
                .await;
        }
        by_itself
    }

    async fn remove(&mut self, id: String) {
        let Some(position) = self.services.iter().position(|live| live.service.id == id) else {
            self.emit(McpEvent::Removed { id }).await;
            return;
        };
        if let Some(setup) =
            sovra_core::raspberry_pi::service_setup(&self.services[position].service)
            && let Err(problem) = self.forget_pi_access(&setup).await
        {
            self.emit(McpEvent::Notice(problem)).await;
            return;
        }
        let live = self.services.remove(position);
        self.programs.remove(&id);
        if let Some((_, listener)) = self.listeners.remove(&id) {
            listener.abort();
        }
        self.cancel_connect(&id);
        // What a renewal under way brings is not kept: nothing may use it.
        self.renewing.remove(&id);
        self.go_on(&id).await;
        self.forget_grant(&live.issuer, &live.service.address).await;
        // How this service knows Sovra goes too, so that connecting it again starts afresh.
        if !live.issuer.is_empty()
            && self
                .services
                .iter()
                .all(|other| other.issuer != live.issuer)
        {
            let known_as = secret_storage_id(&live.issuer, "", SecretKind::Client);
            self.vault.delete(&known_as).await;
        }
        let static_secret = secret_storage_id("", &live.service.address, SecretKind::Static);
        let settings = secret_storage_id("", &id, SecretKind::Settings);
        self.vault.delete(&static_secret).await;
        self.vault.delete(&settings).await;
        self.sync_board();
        self.save_catalogue().await;
        self.save_offered().await;
        tracing::info!(service_id = %id, "service removed");
        self.emit(McpEvent::Removed { id }).await;
    }

    /// Asks a connected service for its resources or prompts. The same checks as a
    /// tool call decide whether the session may reach it; a service run as a program
    /// on this computer offers tools only.
    async fn perform_request(
        &mut self,
        request: sovra_core::mcp::RemoteRequest,
        reply: RequestReply,
        retried: bool,
    ) {
        let id = request.service_id.clone();
        let allowed = (request.session_id.is_empty()
            || self.board.pi_allowed(&request.session_id, &id))
            && self.live(&id).is_some_and(|live| {
                live.service.enabled && live.service.phase == McpPhase::Connected
            });
        let Some(snap) = self.snapshot(&id).filter(|_| allowed) else {
            let text = if self.asks_for_sign_in(&id) {
                ConnectFailure::SignIn.text()
            } else {
                "That service isn't connected for this session. Check it under Connections."
            };
            let _ = reply.send(Err(text.to_owned()));
            return;
        };
        if self.programs.contains_key(&id) {
            let _ = reply.send(Err(format!(
                "{} runs on this computer and offers tools only.",
                snap.name
            )));
            return;
        }
        if self.waits_for_renewal(&id).await {
            self.wait(
                &id,
                Waiting::Request {
                    request,
                    reply,
                    retried,
                },
            );
            return;
        }
        let Some(line) = self.web_line(&id).await else {
            let _ = reply.send(Err(TOOL_FAILED_TEXT.to_owned()));
            return;
        };
        let request_id = line.request_ids[1];
        let body = sovra_core::mcp::service_request(request_id, &line.protocol, &request.request);
        let inbox = self.inbox.clone();
        drop(self.handle.spawn(async move {
            let heard = line.ask(&body, request_id, CALL_TIMEOUT).await;
            let again = Waiting::Request {
                request: request.clone(),
                reply,
                retried: true,
            };
            let Some(Waiting::Request { reply, .. }) =
                hand_back(&inbox, &line, &heard, again, retried).await
            else {
                return;
            };
            let outcome = match heard {
                calls::Heard::Answer {
                    status: 200..300,
                    reply: Some(value),
                } => match rpc_result(&value) {
                    Some(result) => Ok(sovra_core::mcp::ServiceReply::from_result(
                        &request.request,
                        result,
                    )),
                    None => Err(sovra_core::mcp::rpc_error_text(&value)
                        .unwrap_or_else(|| TOOL_FAILED_TEXT.to_owned())),
                },
                calls::Heard::Answer { status: 401, .. } => {
                    Err(ConnectFailure::SignIn.text().to_owned())
                }
                calls::Heard::Answer { .. }
                | calls::Heard::NothingSent
                | calls::Heard::NoAnswer => Err(TOOL_FAILED_TEXT.to_owned()),
            };
            let _ = reply.send(outcome);
        }));
    }

    /// Starts one tool call and returns at once; the answer arrives from a task of
    /// its own, so a slow service never holds up the others.
    /// `retried` is a call being made again after its connection was repaired:
    /// it is never repaired or repeated a second time.
    async fn perform_call(&mut self, request: RemoteCall, reply: Option<CallReply>, retried: bool) {
        let id = request.service_id.clone();
        let allowed = (request.session_id.is_empty()
            || self.board.pi_allowed(&request.session_id, &id))
            && self.live(&id).is_some_and(|live| {
                live.service.enabled
                    && live.service.phase == McpPhase::Connected
                    && live.service.tool_is_on(&request.tool)
            });
        let Some(snap) = self.snapshot(&id).filter(|_| allowed) else {
            let outcome = self.refuse(&request).await;
            if let Some(reply) = reply {
                let _ = reply.send(outcome);
            }
            return;
        };
        let arguments = if request.arguments.is_null() {
            json!({})
        } else {
            request.arguments.clone()
        };
        let events = self.events.clone();
        let session_id = Some(request.session_id.clone()).filter(|id| !id.is_empty());
        let tool = request.tool.clone();
        if let Some(program) = self.programs.get(&id) {
            let line = program.line();
            drop(self.handle.spawn(async move {
                let mut reply = reply;
                let heard = tokio::select! {
                    () = async { if let Some(reply) = &mut reply { reply.closed().await; } else { std::future::pending::<()>().await; } } => return,
                    heard = line.call(&tool, arguments, CALL_TIMEOUT) => heard,
                };
                let (text, widget) = match heard {
                    programs::Heard::Reply(answer) => chat_answer(Some(&answer)),
                    programs::Heard::NothingSent => (TOOL_FAILED_TEXT.to_owned(), None),
                    programs::Heard::NoAnswer => {
                        ("The service took too long to answer.".to_owned(), None)
                    }
                };
                finish_call(&events, snap, tool, text, widget, session_id, reply).await;
            }));
            return;
        }
        if self.waits_for_renewal(&id).await {
            self.wait(
                &id,
                Waiting::Call {
                    request,
                    reply,
                    retried,
                },
            );
            return;
        }
        let Some(line) = self.web_line(&id).await else {
            return;
        };
        let inbox = self.inbox.clone();
        drop(self.handle.spawn(async move {
            let heard = line.call(&tool, &arguments, CALL_TIMEOUT).await;
            let again = Waiting::Call {
                request,
                reply,
                retried: true,
            };
            let Some(Waiting::Call { reply, .. }) =
                hand_back(&inbox, &line, &heard, again, retried).await
            else {
                return;
            };
            let (text, widget) = match heard {
                calls::Heard::Answer {
                    status: 200..300,
                    reply,
                } => chat_answer(reply.as_ref()),
                calls::Heard::Answer { status: 401, .. } => {
                    (ConnectFailure::SignIn.text().to_owned(), None)
                }
                calls::Heard::Answer { .. }
                | calls::Heard::NothingSent
                | calls::Heard::NoAnswer => (TOOL_FAILED_TEXT.to_owned(), None),
            };
            finish_call(&events, snap, tool, text, widget, session_id, reply).await;
        }));
    }

    /// Everything a call to a web address needs, copied out.
    async fn web_line(&mut self, id: &str) -> Option<calls::WebLine> {
        let request_ids = [self.rpc_id(), self.rpc_id()];
        let live = self.live(id)?;
        let address = live.service.address.clone();
        let bearer = if live.uses_static {
            self.read_secret("", &address, SecretKind::Static).await
        } else if live.issuer.is_empty() {
            None
        } else {
            self.read_secret(&live.issuer, &address, SecretKind::Access)
                .await
        };
        Some(calls::WebLine {
            http: self.http.clone(),
            id: id.to_owned(),
            protocol: live.protocol.clone(),
            session: live.session.clone(),
            bearer,
            headers: self.headers_for(&address),
            access: live.access.version,
            access_untried: live.access.untried,
            request_ids,
            address,
        })
    }

    /// A tool call reported that the connection itself is no longer good.
    async fn call_failed(
        &mut self,
        id: &str,
        session: Option<String>,
        access: u64,
        kind: CallFailure,
        again: Option<Box<Waiting>>,
    ) {
        // Only a service that still looks connected is touched: a pause, a
        // removal or a repair already under way wins.
        let connected = self
            .live(id)
            .is_some_and(|live| live.service.enabled && live.service.phase == McpPhase::Connected);
        let uses_static = self.live(id).is_some_and(|live| live.uses_static);
        let same_session = self.live(id).is_some_and(|live| live.session == session);
        let same_access = self
            .live(id)
            .is_some_and(|live| live.access.version == access);
        match kind {
            CallFailure::SignInExpired if !connected => {}
            CallFailure::SignInExpired if uses_static => {
                self.fail(id, ConnectFailure::NeedsSecret).await;
            }
            // Another call found that out first and there is newer access already.
            CallFailure::SignInExpired if !same_access => {}
            CallFailure::SignInExpired => match self.renew(id).await {
                CanRenew::UnderWay => {}
                CanRenew::NotNow => self.fail(id, ConnectFailure::Unreachable).await,
                CanRenew::No => {
                    tracing::info!(service_id = %id, "saved sign-in was refused during a tool call");
                    self.mark(id, McpPhase::NeedsSignIn, ConnectFailure::SignIn.text())
                        .await;
                }
            },
            CallFailure::SessionLost => {
                // A newer session means another call already had this repaired.
                if connected && same_session {
                    tracing::info!(service_id = %id, "service forgot its session; connecting again");
                    self.reconnect(id).await;
                }
            }
        }
        let Some(again) = again else {
            return;
        };
        if self.connects.contains_key(id) || self.renewing.contains_key(id) {
            // Being repaired right now: the call waits for how that ends.
            self.wait(id, *again);
        } else {
            // Already repaired (go again now), or not coming back (say so).
            self.go_on_with(id, *again).await;
        }
    }

    fn asks_for_sign_in(&self, id: &str) -> bool {
        self.live(id)
            .is_some_and(|live| live.service.enabled && live.service.phase == McpPhase::NeedsSignIn)
    }

    fn headers_for(&self, address: &str) -> Vec<(String, String)> {
        self.services
            .iter()
            .find(|live| live.service.address == address && !live.service.transport.is_program())
            .map(|live| live.headers.clone())
            .unwrap_or_default()
    }

    async fn refuse(&mut self, request: &RemoteCall) -> Result<RemoteOutput, String> {
        let name = self
            .live(&request.service_id)
            .map_or_else(|| "Service".to_owned(), |live| live.service.name.clone());
        let text = if self.asks_for_sign_in(&request.service_id) {
            ConnectFailure::SignIn
        } else {
            ConnectFailure::ToolUnavailable
        }
        .text()
        .to_owned();
        self.emit(McpEvent::ToolResult {
            service_id: request.service_id.clone(),
            service_name: name.clone(),
            tool: request.tool.clone(),
            text: text.clone(),
            widget: None,
            session_id: Some(request.session_id.clone()).filter(|id| !id.is_empty()),
        })
        .await;
        Ok(RemoteOutput {
            service_name: name,
            text,
            widget: None,
        })
    }

    fn rpc_id(&mut self) -> u64 {
        let id = self.next_rpc;
        self.next_rpc = self.next_rpc.saturating_add(1);
        id
    }

    fn address_of(&self, id: &str) -> Option<String> {
        self.live(id).map(|live| live.service.address.clone())
    }

    fn issuer_of(&self, id: &str) -> Option<String> {
        self.live(id)
            .map(|live| live.issuer.clone())
            .filter(|issuer| !issuer.is_empty())
    }

    fn auth_of(&self, id: &str) -> Option<AuthorizationServer> {
        self.live(id).and_then(|live| live.auth.clone())
    }

    fn live(&self, id: &str) -> Option<&Live> {
        self.services.iter().find(|live| live.service.id == id)
    }

    fn live_mut(&mut self, id: &str) -> Option<&mut Live> {
        self.services.iter_mut().find(|live| live.service.id == id)
    }

    fn snapshot(&self, id: &str) -> Option<Snap> {
        self.live(id).map(|live| Snap {
            id: live.service.id.clone(),
            name: live.service.name.clone(),
        })
    }

    async fn read_secret(&self, issuer: &str, server: &str, kind: SecretKind) -> Option<String> {
        let id = secret_storage_id(issuer, server, kind);
        let raw = self.vault.get(&id).await?;
        let record: SecretRecord = serde_json::from_str(&raw).ok()?;
        accept_secret(&record, issuer, server, kind).map(str::to_owned)
    }

    /// Whether the secret is now saved on this computer.
    async fn store_secret(
        &mut self,
        issuer: &str,
        server: &str,
        kind: SecretKind,
        value: &str,
    ) -> bool {
        let record = SecretRecord::new(issuer, server, kind, value);
        let Ok(encoded) = serde_json::to_string(&record) else {
            return false;
        };
        let id = secret_storage_id(issuer, server, kind);
        let saved = self.vault.put(&id, &encoded).await;
        if !saved {
            tracing::warn!(?kind, "a connected-service secret could not be saved");
        }
        saved
    }

    async fn store_client(&mut self, issuer: &str, client: &SavedClient) {
        if let Ok(saved) = serde_json::to_string(client) {
            self.store_secret(issuer, "", SecretKind::Client, &saved)
                .await;
        }
    }

    async fn mark(&mut self, id: &str, phase: McpPhase, message: &str) {
        let Some(live) = self.live_mut(id) else {
            return;
        };
        live.service.phase = phase;
        message.clone_into(&mut live.service.message);
        self.sync_board();
        self.save_catalogue().await;
        let service = self.live(id).expect("service still exists").service.clone();
        self.emit(McpEvent::Upsert(service)).await;
        // The repair some tool calls were waiting for has ended without a
        // connection: they are answered now.
        if phase != McpPhase::Connecting {
            self.go_on(id).await;
        }
    }

    async fn fail(&mut self, id: &str, failure: ConnectFailure) {
        self.mark(id, McpPhase::Failed, failure.text()).await;
    }

    async fn publish(&mut self, id: &str) {
        self.sync_board();
        self.save_catalogue().await;
        if let Some(service) = self.live(id).map(|live| live.service.clone()) {
            self.emit(McpEvent::Upsert(service)).await;
        }
    }

    fn sync_board(&mut self) {
        self.sync_actions();
        *self
            .board
            .pi_services
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self
            .services
            .iter()
            .filter_map(|live| {
                sovra_core::raspberry_pi::service_setup(&live.service)
                    .map(|setup| (live.service.id.clone(), setup))
            })
            .collect();
        let offers = self
            .services
            .iter()
            .filter(|live| live.service.enabled && live.service.phase == McpPhase::Connected)
            .flat_map(|live| {
                live.service
                    .tools
                    .iter()
                    .filter(|tool| live.service.tool_is_on(&tool.name))
                    .map(|tool| ToolOffer {
                        service_id: live.service.id.clone(),
                        service_name: live.service.name.clone(),
                        tool: tool.clone(),
                    })
            })
            .collect();
        self.board.replace(offers);
        let services = self.services.iter().map(|live| live.service.clone());
        self.board.services.put(services.collect());
    }

    /// Makes the list of what workflows may use again, when something in it changed.
    fn sync_actions(&mut self) {
        let mut services = self
            .services
            .iter()
            .map(|live| &live.service)
            // A small computer Sovra set up belongs to the chat that paired it.
            .filter(|service| sovra_core::raspberry_pi::service_setup(service).is_none());
        if let Some(made_from) = &self.in_actions
            && made_from.len() == services.clone().count()
            && made_from
                .iter()
                .zip(services.clone())
                .all(|(before, now)| is_the_same_to_workflows(before, now))
        {
            return;
        }
        let services: Vec<McpService> = services.by_ref().cloned().collect();
        let names = services
            .iter()
            .map(|service| (service.id.clone(), service.name.clone()))
            .collect();
        self.actions
            .put(with_connected(builtin_actions(), &services), names);
        self.in_actions = Some(services);
    }

    fn view_state(&self) -> McpState {
        McpState {
            services: self
                .services
                .iter()
                .map(|live| live.service.clone())
                .collect(),
            notice: None,
            local_services: self.local_reports.clone(),
        }
    }

    async fn save_catalogue(&mut self) {
        // What was not read yet is not written over.
        if self.unread {
            return;
        }
        let entries: Vec<CatalogueEntry> = self
            .services
            .iter()
            .map(|live| CatalogueEntry {
                id: live.service.id.clone(),
                name: live.service.name.clone(),
                address: live.service.address.clone(),
                issuer: live.issuer.clone(),
                transport: live.service.transport.clone(),
                enabled: live.service.enabled,
                disabled_tools: live.service.disabled_tools.clone(),
                header_names: live.service.header_names.clone(),
                approved: live.approved.clone(),
                workflows: live.service.workflows.clone(),
            })
            .collect();
        if self.catalogue_path.is_some() {
            self.write_catalogue_file(&entries).await;
        } else if let Ok(encoded) = serde_json::to_string(&entries) {
            self.vault.put(CATALOGUE_ID, &encoded).await;
        }
    }

    /// Written beside the list, synced, then renamed over it, so a crash or a
    /// power cut never leaves half a list.
    async fn write_catalogue_file(&self, entries: &[CatalogueEntry]) -> bool {
        let Some(path) = &self.catalogue_path else {
            return false;
        };
        let file = CatalogueFile {
            version: CATALOGUE_VERSION,
            services: Vec::new(),
        };
        let Ok(mut value) = serde_json::to_value(&file) else {
            return false;
        };
        value["services"] = serde_json::to_value(entries).unwrap_or_default();
        let Ok(bytes) = serde_json::to_vec_pretty(&value) else {
            return false;
        };
        let aad = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("services.json")
            .as_bytes();
        let Ok(encoded) = self
            .file_vault
            .encrypt_for(crate::vault::DOMAIN_MCP, aad, &bytes)
        else {
            tracing::warn!("could not encrypt connected services list");
            return false;
        };
        let path = path.clone();
        let written =
            tokio::task::spawn_blocking(move || crate::terminal::replace_file(&path, &encoded))
                .await
                .unwrap_or_else(|error| Err(std::io::Error::other(error)));
        if let Err(error) = &written {
            tracing::warn!(%error, "could not save connected services list");
        }
        written.is_ok()
    }

    async fn emit(&self, event: McpEvent) {
        let _ = self.events.send(Event::Mcp(event)).await;
    }
}

struct Snap {
    id: String,
    name: String,
}

impl Waiting {
    /// Nobody waits for the answer any more.
    fn is_over(&self) -> bool {
        match self {
            Self::Call { reply, .. } => reply
                .as_ref()
                .is_some_and(tokio::sync::oneshot::Sender::is_closed),
            Self::Request { reply, .. } => reply.is_closed(),
            Self::Ready(reply) => reply.is_closed(),
        }
    }
}

/// Tells the actor when what came back means that the connection itself has to be put
/// right, and hands `again` over with it, to be made once more after that. Gives it back
/// when it is to be answered as it stands: it was made twice already (`retried`), all is
/// well, or Sovra is closing.
async fn hand_back(
    inbox: &async_channel::WeakSender<Input>,
    line: &calls::WebLine,
    heard: &calls::Heard,
    again: Waiting,
    retried: bool,
) -> Option<Waiting> {
    let Some(inbox) = inbox.upgrade() else {
        return Some(again);
    };
    let Some(kind) = line.trouble(heard) else {
        if line.access_untried && matches!(heard, calls::Heard::Answer { .. }) {
            let _ = inbox
                .send(Input::AccessTaken {
                    id: line.id.clone(),
                    access: line.access,
                })
                .await;
        }
        return Some(again);
    };
    let (again, kept) = if retried {
        (None, Some(again))
    } else {
        (Some(Box::new(again)), None)
    };
    let sent = inbox
        .send(Input::CallFailed {
            id: line.id.clone(),
            session: line.session.clone(),
            access: line.access,
            kind,
            again,
        })
        .await;
    match sent {
        Err(async_channel::SendError(Input::CallFailed {
            again: Some(again), ..
        })) => Some(*again),
        Ok(()) | Err(_) => kept,
    }
}

/// What a chat is told: what the service returned, or a plain sentence.
fn chat_answer(reply: Option<&Value>) -> (String, Option<AgUiWidget>) {
    reply
        .and_then(rpc_result)
        .map(|result| (parse_tool_text(result), parse_tool_widget(result)))
        .filter(|(text, _)| !text.is_empty())
        .unwrap_or_else(|| (TOOL_FAILED_TEXT.to_owned(), None))
}

const UNREADABLE_LIST_TEXT: &str = "Sovra couldn't read your saved list of MCP servers, so it started with an empty one. The old list is kept beside it, in a file whose name ends in “unreadable”.";
const SIGN_IN_NOT_SAVED_TEXT: &str = "You're signed in, but Sovra couldn't save the sign-in on this computer, so it will ask again next time.";

/// Fingerprint of a program together with its private settings' values.
fn fingerprint_of(transport: &McpTransport, settings: &[(String, String)]) -> Option<String> {
    let values: Vec<(&str, &str)> = settings
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    approval_fingerprint_with_values(transport, &values)
}

/// Every address in a service's sign-in details may be used for that service.
fn sign_in_endpoints_ok(server: &AuthorizationServer, service_address: &str) -> bool {
    let usable = |url: &str| endpoints::check_sign_in_url(url, service_address).is_some();
    usable(&server.authorization_endpoint)
        && usable(&server.token_endpoint)
        && server.registration_endpoint.as_deref().is_none_or(usable)
}

/// One sentence naming the tools of `service` that were not kept.
fn left_out_notice(service: &str, left_out: &[String]) -> Option<String> {
    const NAMED: usize = 5;
    if left_out.is_empty() {
        return None;
    }
    let mut names = left_out
        .iter()
        .take(NAMED)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if left_out.len() > NAMED {
        let more = format!(" and {} more", left_out.len() - NAMED);
        names.push_str(&more);
    }
    Some(format!(
        "{service} has tools Sovra can't use (too many, too large, or named like another tool), so these were left out: {names}."
    ))
}

/// The reply to request `id` in a body that is JSON or an event stream. A
/// stream may carry other messages; one that answers this id wins.
fn reply_json(body: &str, id: u64) -> Option<Value> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<Value>(trimmed)
        .ok()
        .or_else(|| json_from_sse_for(trimmed, Some(&json!(id))))
        .or_else(|| json_from_body(trimmed))
}

const FULL_TEXT: &str =
    "You already have the most MCP servers Sovra can keep. Remove one you don't use first.";

fn label_for(name: &str) -> String {
    if name.trim().is_empty() {
        "Server in pasted setup".to_owned()
    } else {
        name.trim().to_owned()
    }
}

/// Emits the tool result to the chat and answers the waiting model turn.
async fn finish_call(
    events: &Sender<Event>,
    snap: Snap,
    tool: String,
    text: String,
    widget: Option<AgUiWidget>,
    session_id: Option<String>,
    reply: Option<CallReply>,
) {
    let output = RemoteOutput {
        service_name: snap.name.clone(),
        text: text.clone(),
        widget: widget.clone(),
    };
    let _ = events
        .send(Event::Mcp(McpEvent::ToolResult {
            service_id: snap.id,
            service_name: snap.name,
            tool,
            text,
            widget,
            session_id,
        }))
        .await;
    if let Some(reply) = reply {
        let _ = reply.send(Ok(output));
    }
}

/// One request to a service, ready to be sent. `None` when the address or the body
/// cannot be used.
#[expect(
    clippy::too_many_arguments,
    reason = "one MCP request: transport fields, credentials and the body"
)]
fn mcp_request(
    http: &reqwest::Client,
    url: &str,
    protocol: &str,
    session: Option<&str>,
    bearer: Option<&str>,
    bound_server: &str,
    body: &Value,
    headers: &[(String, String)],
    timeout: Duration,
) -> Option<reqwest::RequestBuilder> {
    let origin = request_origin(url)?;
    let payload = serde_json::to_string(body).ok()?;
    let mut request = http
        .post(url)
        .timeout(timeout)
        .header("Content-Type", "application/json")
        .header("Accept", ACCEPT_HEADER)
        .header(PROTOCOL_HEADER, protocol)
        .header("Origin", origin)
        .body(payload);
    if protocol == PROTOCOL_MODERN
        && let Some(method) = body.get("method").and_then(Value::as_str)
    {
        request = request.header(METHOD_HEADER, method);
        if let Some(name) = mirrored_name(body) {
            request = request.header(NAME_HEADER, header_field_value(name));
        }
    }
    if protocol == PROTOCOL_LEGACY
        && let Some(session) = session.filter(|session| !session.is_empty())
    {
        request = request.header("Mcp-Session-Id", session);
    }
    // Saved headers and tokens go only to the exact address they were saved for.
    let bound = token_may_be_sent(bound_server, url);
    let mut sets_authorization = false;
    if bound {
        for (name, value) in headers
            .iter()
            .filter(|(name, value)| header_allowed(name, value))
        {
            sets_authorization |= name.eq_ignore_ascii_case("authorization");
            request = request.header(name.as_str(), value.as_str());
        }
    }
    if let Some(token) = bearer.filter(|_| bound && !sets_authorization) {
        let mut header = String::from("Bearer ");
        header.push_str(token);
        request = request.header("Authorization", header);
    }
    Some(request)
}

/// Where a service that answered "sign in first" says to do it: its own
/// description, then the sign-in service's. `None` when it names nowhere (it
/// wants a secret instead). Everything the service names is checked before
/// Sovra asks it anything.
async fn find_sign_in(
    http: &reqwest::Client,
    service_id: &str,
    address: &str,
    www_authenticate: &str,
) -> Result<Option<AuthorizationServer>, ConnectFailure> {
    let discovered = discover(http, address, www_authenticate).await?;
    if discovered
        .as_ref()
        .is_some_and(|resource| !resource.is_about(address))
    {
        tracing::warn!(%service_id, "a service's sign-in details are about another address");
        return Err(ConnectFailure::SignInMismatch);
    }
    let Some(issuer) = discovered
        .as_ref()
        .and_then(|resource| resource.authorization_servers.first())
        .cloned()
    else {
        return Ok(None);
    };
    // Everything from here on is named by the service, not by the person.
    let Some(metadata_url) = endpoints::check_sign_in_url(&issuer, address)
        .and_then(|_| authorization_server_metadata_url(&issuer))
        .filter(|url| endpoints::check_sign_in_url(url, address).is_some())
    else {
        tracing::warn!(%service_id, "refused the sign-in address a service named");
        return Err(ConnectFailure::SignIn);
    };
    let metadata = get_text(http, address, &metadata_url).await?;
    let Some(server) = parse_authorization_server(&metadata)
        .filter(|server| sign_in_endpoints_ok(server, address))
    else {
        tracing::warn!(%service_id, "refused a service's sign-in details");
        return Err(ConnectFailure::SignIn);
    };
    if !server.is_the_one_at(&issuer) {
        tracing::warn!(%service_id, "a sign-in service says it is another one");
        return Err(ConnectFailure::SignInMismatch);
    }
    if !server.checks_who_began {
        tracing::warn!(%service_id, "a sign-in service does not check who began the sign-in");
        return Err(ConnectFailure::UnsafeSignIn);
    }
    Ok(Some(server))
}

async fn discover(
    http: &reqwest::Client,
    address: &str,
    www_authenticate: &str,
) -> Result<Option<sovra_core::mcp::ProtectedResource>, ConnectFailure> {
    if let Some(url) = resource_metadata_parameter(www_authenticate) {
        // Named by the service in a header: checked before Sovra asks it anything.
        if endpoints::check_sign_in_url(&url, address).is_none() {
            return Err(ConnectFailure::SignIn);
        }
        let body = get_text(http, address, &url).await?;
        return parse_protected_resource(&body)
            .map(Some)
            .ok_or(ConnectFailure::SignIn);
    }
    for url in protected_resource_well_known_urls(address) {
        if let Ok(body) = get_text(http, address, &url).await
            && let Some(resource) = parse_protected_resource(&body)
        {
            return Ok(Some(resource));
        }
    }
    Ok(None)
}

async fn get_text(
    http: &reqwest::Client,
    service: &str,
    url: &str,
) -> Result<String, ConnectFailure> {
    let reply = get_reply(http, service, url).await?;
    if (200..300).contains(&reply.status) {
        Ok(reply.body)
    } else {
        Err(ConnectFailure::SignIn)
    }
}

/// Opens the door the sign-in page will come back to and introduces Sovra to
/// the sign-in service (`endpoint` is already checked).
async fn register(
    http: &reqwest::Client,
    service: &str,
    endpoint: &str,
    renews: bool,
) -> Result<Registration, ConnectFailure> {
    let (listener, port) = sign_in_door(None).await?;
    let document = dynamic_registration_document(&way_back(port), renews);
    let payload = serde_json::to_string(&document).map_err(|_| ConnectFailure::Unreachable)?;
    let fetch = sign_in_client(http, service, endpoint).await?;
    let response = fetch
        .client
        .post(&fetch.url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(payload)
        .send()
        .await
        .map_err(|_| ConnectFailure::Unreachable)?;
    let reply = reply_from(response).await?;
    Ok(Registration {
        listener,
        port,
        renews,
        reply,
    })
}

/// Opens the door on this computer that the sign-in page comes back to: at `port` when
/// that is still free, and at any other otherwise.
async fn sign_in_door(port: Option<u16>) -> Result<(TcpListener, u16), ConnectFailure> {
    let mut listener = None;
    if let Some(port) = port {
        listener = TcpListener::bind(("127.0.0.1", port)).await.ok();
    }
    let listener = match listener {
        Some(listener) => listener,
        None => TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|_| ConnectFailure::SignIn)?,
    };
    let port = listener
        .local_addr()
        .map_err(|_| ConnectFailure::SignIn)?
        .port();
    Ok((listener, port))
}

fn way_back(port: u16) -> String {
    format!("http://127.0.0.1:{port}/callback")
}

/// Trades the code the sign-in page came back with for access, and for what renews it
/// when the service gives that.
async fn exchange_code(
    http: &reqwest::Client,
    pending: &PendingSignIn,
    callback: &SignInCallback,
) -> Option<(Grant, Option<Renewal>)> {
    let (server, client) = (&pending.server, &pending.client);
    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", callback.code.as_str()),
        ("redirect_uri", pending.redirect.as_str()),
        ("client_id", client.client_id.as_str()),
        ("code_verifier", pending.proof.verifier()),
        ("resource", pending.resource.as_str()),
    ];
    if let Some(secret) = client.client_secret.as_deref() {
        pairs.push(("client_secret", secret));
    }
    let body = form_body(&pairs);
    // The code, its proof and the client secret go only to a checked address.
    let token_endpoint = endpoints::check_sign_in_url(&server.token_endpoint, &pending.resource)?;
    let fetch = sign_in_client(http, &pending.resource, token_endpoint.as_str())
        .await
        .ok()?;
    let reply = fetch
        .client
        .post(&fetch.url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .body(body)
        .send()
        .await
        .ok()?;
    let status = reply.status().as_u16();
    let text = read_limited(reply).await.ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    let value = json_from_body(&text)?;
    let returned = value.get("iss").and_then(Value::as_str);
    if !authorization_issuer_ok(&server.issuer, returned) {
        return None;
    }
    let grant = Grant::read(&value)?;
    let renewal = Renewal::after_sign_in(
        &grant,
        &server.token_endpoint,
        &client.client_id,
        client.client_secret.as_deref(),
        renewal::now_secs(),
    );
    Some((grant, renewal))
}

async fn resolve_sign_in_host(name: &str) -> Option<Vec<std::net::IpAddr>> {
    let mut found = Vec::new();
    for address in tokio::net::lookup_host((name, 0)).await.ok()? {
        let ip = address.ip();
        if !found.contains(&ip) {
            found.push(ip);
        }
    }
    if found.is_empty() { None } else { Some(found) }
}

struct PinnedFetch {
    client: reqwest::Client,
    /// The address that was classified. The request uses this, not a later string.
    url: String,
}

async fn sign_in_client(
    shared: &reqwest::Client,
    service: &str,
    url: &str,
) -> Result<PinnedFetch, ConnectFailure> {
    let answers = if let Some(name) = endpoints::public_dns_name(url, service) {
        Some(
            resolve_sign_in_host(&name)
                .await
                .ok_or(ConnectFailure::SignIn)?,
        )
    } else {
        None
    };
    let prepared = endpoints::prepare_sign_in(url, service, answers.as_deref())
        .ok_or(ConnectFailure::SignIn)?;
    let url = prepared.url().to_string();
    let client = prepared
        .open(shared, CONNECT_TIMEOUT, REQUEST_TIMEOUT)
        .client;
    Ok(PinnedFetch { client, url })
}

async fn get_reply(
    http: &reqwest::Client,
    service: &str,
    url: &str,
) -> Result<Reply, ConnectFailure> {
    let fetch = sign_in_client(http, service, url).await?;
    let response = fetch
        .client
        .get(&fetch.url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|_| ConnectFailure::Unreachable)?;
    reply_from(response).await
}

fn registered_client(status: u16, body: &str, port: u16, renews: bool) -> Option<SavedClient> {
    if !(200..300).contains(&status) {
        return None;
    }
    let value = json_from_body(body)?;
    let client_id = value.get("client_id")?.as_str()?.trim();
    if client_id.is_empty() {
        return None;
    }
    let client_secret = value
        .get("client_secret")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|secret| !secret.is_empty())
        .map(str::to_owned);
    Some(SavedClient {
        client_id: client_id.to_owned(),
        client_secret,
        port: Some(port),
        renews,
        by_person: false,
    })
}

fn callback_from_redirect(location: Option<&str>, redirect: &str) -> Option<SignInCallback> {
    let location = location?;
    let rest = location.strip_prefix(redirect)?;
    let query = rest.strip_prefix('?').unwrap_or("");
    if !rest.is_empty() && !rest.starts_with('?') {
        return None;
    }
    parse_sign_in_callback(&format!("GET /callback?{query} HTTP/1.1"))
}

fn form_body(pairs: &[(&str, &str)]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (name, value) in pairs {
        serializer.append_pair(name, value);
    }
    serializer.finish()
}

async fn reply_from(response: reqwest::Response) -> Result<Reply, ConnectFailure> {
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = read_limited(response).await?;
    Ok(Reply {
        status,
        session: header_text(&headers, "mcp-session-id"),
        www_authenticate: header_text(&headers, "www-authenticate").unwrap_or_default(),
        location: header_text(&headers, "location"),
        body,
    })
}

/// Reads a reply without trusting its declared length: it stops as soon as more
/// than [`BODY_LIMIT`] has arrived, so a service can't fill memory.
async fn read_limited(mut response: reqwest::Response) -> Result<String, ConnectFailure> {
    if response
        .content_length()
        .is_some_and(|size| size > BODY_LIMIT as u64)
    {
        return Err(ConnectFailure::Unreachable);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ConnectFailure::Unreachable)?
    {
        if chunk.len() > BODY_LIMIT.saturating_sub(bytes.len()) {
            return Err(ConnectFailure::Unreachable);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn header_text(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Waits at the loopback door for the browser to come back with the sign-in.
///
/// Each connection is read in a task of its own, so a browser's spare
/// connection that sends nothing never delays the real one. A request that does
/// not carry this sign-in's state gets the failure page and is otherwise
/// ignored: any page or program on this computer can reach the port, and none
/// of them may cancel the sign-in.
async fn wait_for_sign_in(
    listener: TcpListener,
    expected_state: String,
) -> Result<SignInCallback, ConnectFailure> {
    let (found_tx, found_rx) = async_channel::bounded(1);
    // Dropped with this future, which stops every connection still being read.
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            found = found_rx.recv() => {
                if let Ok(outcome) = found {
                    return outcome;
                }
            }
            accepted = listener.accept() => {
                let (stream, peer) = accepted.map_err(|_| ConnectFailure::SignIn)?;
                if !peer.ip().is_loopback() || connections.len() >= CALLBACK_CONNECTIONS {
                    continue;
                }
                connections.spawn(answer_callback(
                    stream,
                    expected_state.clone(),
                    found_tx.clone(),
                ));
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

/// Reads one request at the sign-in door and answers it.
async fn answer_callback(
    mut stream: tokio::net::TcpStream,
    expected_state: String,
    found: Sender<Result<SignInCallback, ConnectFailure>>,
) {
    let Ok(line) =
        tokio::time::timeout(CALLBACK_READ_TIMEOUT, read_request_line(&mut stream)).await
    else {
        return;
    };
    let Some(line) = line else { return };
    if !line.contains("/callback") {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n")
            .await;
        return;
    }
    let callback = parse_sign_in_callback(&line)
        .filter(|callback| constant_time_str_eq(&callback.state, &expected_state));
    let _ = stream
        .write_all(callback_page(callback.is_some()).as_bytes())
        .await;
    let _ = stream.shutdown().await;
    match callback {
        Some(callback) => {
            let _ = found.send(Ok(callback)).await;
        }
        // The sign-in page itself said no (it knows the state): stop waiting.
        None if callback_state(&line)
            .is_some_and(|state| constant_time_str_eq(&state, &expected_state)) =>
        {
            let _ = found.send(Err(ConnectFailure::SignIn)).await;
        }
        None => {}
    }
}

/// The first line of an HTTP request, read until its line end (bounded).
async fn read_request_line(stream: &mut tokio::net::TcpStream) -> Option<String> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !buffer.contains(&b'\n') && buffer.len() < LOOPBACK_LIMIT {
        let length = stream.read(&mut chunk).await.ok()?;
        if length == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..length]);
    }
    let text = String::from_utf8_lossy(&buffer);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// The `state` a callback request carries, whatever else it does or doesn't.
fn callback_state(request_line: &str) -> Option<String> {
    let target = request_line.split_whitespace().nth(1)?;
    let (_, query) = target.split_once('?')?;
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(name, _)| name == "state")
        .map(|(_, value)| value.into_owned())
}

#[cfg(test)]
mod tests;
