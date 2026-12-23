//! Runs a Code project on an external coding engine. Starts its
//! program, speaks the Agent Client Protocol to it over its pipes, and turns what it
//! says into the same events Sovra's own helper produces. The protocol and every
//! decision live in `sovra_core::code::acp`; this file owns the process and the IO.
//!
//! One program per open project, kept between requests so the engine keeps its
//! conversation. Sovra's permission setting stays in charge: whenever the engine
//! asks whether it may do something, Sovra's rules answer or the usual card asks.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::StreamExt as _;
use futures::stream::FuturesUnordered;
use serde_json::Value;
use sovra_core::Event;
use sovra_core::code::acp::{
    self, Fold, Hello, Incoming, PermissionAsk, RpcError, Step, ToolServer,
};
use sovra_core::code::engine::{AskFirst, CodeEngine, ENGINES, engine_mode};
use sovra_core::code::{
    CallState, CheckContext, CodeAnswer, CodeEvent, Decision, PermissionMode, proposal,
};
use sovra_core::terminal::HostOs;
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWriteExt as _, BufReader,
};
use tokio::sync::oneshot;

use super::events::Events;
use super::turn::{Shared, ask_note, deny_note};
use crate::terminal::LoginEnvironment;

/// An engine fetched on first use (`npx`) may download before it answers.
const START_TIMEOUT: Duration = Duration::from_secs(240);
/// Opening or reopening a conversation, and small settings requests.
const SESSION_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a stopped request may take to wind down before the next one starts.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(15);
/// The end of the engine's error output kept to explain a failure.
const LAST_WORDS: usize = 12;

type Reply = Result<Value, RpcError>;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // Each critical section is a single map or value update.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Which engines have their program on this computer, by id.
pub(super) async fn found(
    environment: Option<&LoginEnvironment>,
    home: Option<&std::path::Path>,
) -> Vec<String> {
    let path = search_path(environment, home).await;
    tokio::task::spawn_blocking(move || {
        ENGINES
            .iter()
            .filter(|engine| launch(engine, path.as_ref()).is_some())
            .map(|engine| engine.id.to_owned())
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Where programs are looked for: the person's `PATH`, then the folders these
/// helpers install themselves into, which a `PATH` read when Sovra started does
/// not have yet for a helper set up a moment ago.
pub(super) async fn search_path(
    environment: Option<&LoginEnvironment>,
    home: Option<&std::path::Path>,
) -> Option<OsString> {
    let path = match environment {
        Some(environment) => environment.search_path().await,
        None => std::env::var_os("PATH"),
    };
    let Some(home) = home else {
        return path;
    };
    let folders = path.iter().flat_map(std::env::split_paths).chain(
        sovra_core::code::engine::INSTALL_FOLDERS
            .iter()
            .map(|folder| home.join(folder)),
    );
    std::env::join_paths(folders).ok().or(path)
}

/// The first of an engine's launch commands whose program exists, resolved.
fn launch(
    engine: &CodeEngine,
    path: Option<&OsString>,
) -> Option<(OsString, &'static [&'static str])> {
    engine.launches.iter().find_map(|launch| {
        let program = crate::mcp::resolve_program(launch.program, path);
        std::path::Path::new(&program)
            .is_file()
            .then_some((program, launch.args))
    })
}

/// How long a helper may take to say whether somebody is signed in.
const ACCOUNT_TIMEOUT: Duration = Duration::from_secs(30);
/// Signing in on the maker's page is done by a person, who may take a while. This
/// is for one press of **Sign in**, however many ways the helper offers; the
/// person can stop it sooner.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// A launch that fetches the helper from the network when it is not there yet.
/// Nothing is fetched just to look: that waits until the person asks for something.
fn fetches(launch: &sovra_core::code::engine::EngineLaunch) -> bool {
    launch.program == "npx"
}

/// What starting a helper outside any project needs.
#[derive(Clone)]
pub(super) struct Reach {
    pub(super) environment: Option<LoginEnvironment>,
    pub(super) home: Option<std::path::PathBuf>,
    pub(super) spawner: tokio::runtime::Handle,
    pub(super) version: &'static str,
}

/// Whether somebody is signed in to a helper, as far as it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Account {
    SignedIn,
    SignedOut,
    /// It was not asked (asking would fetch it from the network), or it gave no
    /// clear answer. Nothing is claimed either way.
    Unknown,
}

/// A helper's program, started and greeted, with no conversation yet. The empty
/// folder it runs in goes when this does.
struct Greeted {
    connection: Connection,
    hello: Hello,
    folder: tempfile::TempDir,
}

impl Greeted {
    fn folder(&self) -> String {
        self.folder.path().to_string_lossy().into_owned()
    }
}

/// Starts `engine` in an empty folder of its own and greets it. `None` when its
/// program is not here, could not start, or (without `fetch`) would be fetched.
async fn greet(engine: &'static CodeEngine, reach: &Reach, fetch: bool) -> Option<Greeted> {
    let path = search_path(reach.environment.as_ref(), reach.home.as_deref()).await;
    let found = tokio::task::spawn_blocking(move || {
        engine
            .launches
            .iter()
            .filter(|launch| fetch || !fetches(launch))
            .find_map(|launch| {
                let program = crate::mcp::resolve_program(launch.program, path.as_ref());
                std::path::Path::new(&program)
                    .is_file()
                    .then_some((program, launch.args))
            })
    })
    .await
    .ok()
    .flatten();
    let (program, args) = found?;
    let folder = tokio::task::spawn_blocking(tempfile::tempdir)
        .await
        .ok()?
        .ok()?;
    let variables = match &reach.environment {
        Some(environment) => environment.variables().await,
        None => Vec::new(),
    };
    let connection = Connection::spawn(
        &program,
        args,
        &folder.path().to_string_lossy(),
        &variables,
        engine,
        false,
        &reach.spawner,
    )
    .ok()?;
    let mut hello = Hello::read(
        &connection
            .request(|id| acp::initialize(id, reach.version), START_TIMEOUT)
            .await
            .ok()?,
    );
    if engine.id == "antigravity" {
        // Google's unified browser handles personal and enterprise accounts.
        // Never fall through to unrelated API keys or cloud credentials.
        hello.sign_in_methods.retain(|id| id == "oauth-personal");
    }
    (hello.protocol == acp::PROTOCOL_VERSION).then_some(Greeted {
        connection,
        hello,
        folder,
    })
}

/// Asks a greeted helper whether somebody is signed in, by opening a conversation
/// in `folder` (an empty one): a helper nobody is signed in to refuses that. No
/// request is sent, so nothing is spent.
async fn signed_in(connection: &Connection, folder: &str, within: Duration) -> Account {
    match connection
        .request(|id| acp::new_session(id, folder, &[]), within)
        .await
    {
        Ok(_) => Account::SignedIn,
        Err(Failure::Refused(error)) if error.needs_sign_in() => Account::SignedOut,
        Err(Failure::Refused(_) | Failure::Ended(_) | Failure::Slow) => Account::Unknown,
    }
}

/// Whether somebody is signed in to `engine`. With `fetch` unset a helper that
/// starts through `npx` is not asked.
pub(super) async fn account(engine: &'static CodeEngine, reach: &Reach, fetch: bool) -> Account {
    let Some(greeted) = greet(engine, reach, fetch).await else {
        return Account::Unknown;
    };
    signed_in(&greeted.connection, &greeted.folder(), ACCOUNT_TIMEOUT).await
}

/// Signs in through the helper itself: each sign-in it offers to carry out is asked
/// for in turn (its own page opens in the browser and it waits), until it opens a
/// conversation. `false` when it offers none, or none of them worked.
///
/// `wait` is for all of them together, and the first one the helper does not
/// answer in time ends the trying: the caller goes on to the tool's own login
/// command. With `probe_first` unset the helper is not asked whether somebody is
/// signed in already, because it refused real work and its word on that is doubted.
async fn sign_in_over(
    connection: &Connection,
    hello: &Hello,
    folder: &str,
    wait: Duration,
    probe_first: bool,
) -> bool {
    if probe_first && signed_in(connection, folder, ACCOUNT_TIMEOUT).await == Account::SignedIn {
        return true;
    }
    let until = tokio::time::Instant::now() + wait;
    for method in &hello.sign_in_methods {
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        match connection
            .request(|id| acp::authenticate(id, method), left)
            .await
        {
            Ok(_) => {
                if signed_in(connection, folder, ACCOUNT_TIMEOUT).await == Account::SignedIn {
                    return true;
                }
            }
            Err(Failure::Slow) => return false,
            Err(Failure::Refused(_) | Failure::Ended(_)) => {}
        }
    }
    false
}

/// How a press of **Sign in** went on.
pub(super) enum SignIn {
    /// Somebody is signed in.
    Done,
    /// The tool's own login command is to run in a terminal.
    Terminal {
        program: OsString,
        args: &'static [&'static str],
        variables: Vec<(OsString, OsString)>,
    },
    /// Sovra knows no command for it here.
    Walkthrough,
}

/// Signs in to `engine`: through the helper when it offers that, otherwise by its
/// own login command, which the caller runs in a terminal.
pub(super) async fn sign_in(
    engine: &'static CodeEngine,
    reach: &Reach,
    probe_first: bool,
) -> SignIn {
    // The person asked, so a helper that has to be fetched is fetched.
    if let Some(greeted) = greet(engine, reach, true).await
        && sign_in_over(
            &greeted.connection,
            &greeted.hello,
            &greeted.folder(),
            SIGN_IN_TIMEOUT,
            probe_first,
        )
        .await
    {
        return SignIn::Done;
    }
    let Some(login) = engine.login else {
        return SignIn::Walkthrough;
    };
    let path = search_path(reach.environment.as_ref(), reach.home.as_deref()).await;
    let program = tokio::task::spawn_blocking(move || {
        let program = crate::mcp::resolve_program(login.program, path.as_ref());
        std::path::Path::new(&program).is_file().then_some(program)
    })
    .await
    .ok()
    .flatten();
    let Some(program) = program else {
        return SignIn::Walkthrough;
    };
    let variables = match &reach.environment {
        Some(environment) => environment.variables().await,
        None => Vec::new(),
    };
    SignIn::Terminal {
        program,
        args: login.args,
        variables,
    }
}

/// What Sovra tells an engine before a request that the person did not type:
/// choices they made in Sovra, how to reach what Sovra remembers, and, for an
/// engine that has just joined the project, what was said so far.
pub(super) fn context(
    language: Option<&str>,
    device: Option<String>,
    knowledge: bool,
    neighbours: Option<String>,
    recap: Option<String>,
) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(language) = language {
        parts.push(format!(
            "The person wants new code written in {language}, unless the project already uses another language."
        ));
    }
    parts.extend(device);
    if knowledge {
        parts.push(
            "The `search_knowledge` tool from the sovra server searches what Sovra remembers about this person and their work: preferences, decisions, notes and knowledge they added. Use it before asking something they may already have told Sovra."
                .to_owned(),
        );
    }
    parts.extend(neighbours);
    parts.extend(recap);
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// How long an installer may take before Sovra gives up on it.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
/// Keep the installer's last output without allowing it to fill memory.
const MAX_INSTALL_OUTPUT_BYTES: usize = 64 * 1024;

/// Runs an engine's own installer in the person's home folder, as their login shell
/// would. Nothing is typed into it. On failure returns the end of what it printed.
pub(super) async fn install(
    command: &str,
    environment: Option<&LoginEnvironment>,
    home: Option<&std::path::Path>,
) -> Result<(), String> {
    let variables = match environment {
        Some(environment) => environment.variables().await,
        None => Vec::new(),
    };
    let mut shell = tokio::process::Command::new("sh");
    shell
        .arg("-c")
        .arg(command)
        .envs(variables.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(home) = home {
        shell.current_dir(home);
    }
    crate::terminal::own_process_group(&mut shell);
    let mut child = shell
        .spawn()
        .map_err(|error| format!("the installer couldn't start ({error})"))?;
    let _tree = crate::terminal::GroupGuard::new(child.id());
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "the installer's output wasn't opened".to_owned())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "the installer's error output wasn't opened".to_owned())?;
    let output = async {
        // Read both pipes while waiting, retaining only their bounded tails. Keeping
        // draining after the limit prevents a verbose installer from blocking on a
        // full pipe while its exit status is collected.
        let (stdout, stderr, status) = tokio::join!(
            read_output_tail(stdout),
            read_output_tail(stderr),
            child.wait(),
        );
        let status = status.map_err(|error| format!("the installer stopped ({error})"))?;
        let stdout = stdout.map_err(|error| format!("couldn't read installer output ({error})"))?;
        let stderr =
            stderr.map_err(|error| format!("couldn't read installer error output ({error})"))?;
        Ok::<_, String>((status, stdout, stderr))
    };
    let (status, stdout, stderr) = match tokio::time::timeout(INSTALL_TIMEOUT, output).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Err(error),
        Err(_) => return Err("the installer took more than ten minutes".to_owned()),
    };
    if status.success() {
        return Ok(());
    }
    // What it printed as an error, from either pipe, is the best explanation there is.
    // Installers differ on which pipe they complain to, so both are read as one.
    let printed = format!(
        "{}\n{}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );
    Err(sovra_core::code::engine::install_failure_words(&printed)
        .unwrap_or_else(|| "the installer ended without saying why".to_owned()))
}

/// Drains a child pipe while retaining only its last `MAX_INSTALL_OUTPUT_BYTES`.
async fn read_output_tail(mut reader: impl AsyncRead + Unpin) -> std::io::Result<Vec<u8>> {
    let mut output = VecDeque::with_capacity(MAX_INSTALL_OUTPUT_BYTES);
    let mut buffer = [0; 4096];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            return Ok(output.into_iter().collect());
        }
        output.extend(&buffer[..read]);
        let excess = output.len().saturating_sub(MAX_INSTALL_OUTPUT_BYTES);
        if excess > 0 {
            output.drain(..excess);
        }
    }
}

/// The pipes to one running engine. Dropping it stops the program and everything
/// it started.
#[path = "terminal_agents/delivery.rs"]
pub(super) mod delivery;

struct Connection {
    outgoing: async_channel::Sender<String>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Reply>>>>,
    /// Told whenever a reply arrives, so a caller can wait for a stopped request
    /// to be answered.
    answered: Arc<tokio::sync::Notify>,
    /// Set once the program's output has ended: nothing sent from then on is
    /// read, so nothing more is asked of it.
    ended: Arc<AtomicBool>,
    /// Where the engine's requests and updates go while a request runs. With no
    /// listener they are dropped: a reopened conversation replays its history,
    /// which the Code page already shows.
    listener: Arc<Mutex<Option<async_channel::Sender<Incoming>>>>,
    last_words: Arc<Mutex<VecDeque<String>>>,
    next_id: AtomicU64,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// The program and everything it started; absent only in tests, which play
    /// the engine themselves.
    program: Option<(tokio::process::Child, crate::terminal::GroupGuard)>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        // Dropping the program's handles stops it and everything it started.
        self.program.take();
    }
}

impl Connection {
    fn spawn(
        program: &OsString,
        args: &[&str],
        folder: &str,
        variables: &[(OsString, OsString)],
        engine: &CodeEngine,
        without_key: bool,
        spawner: &tokio::runtime::Handle,
    ) -> std::io::Result<Self> {
        let mut command = tokio::process::Command::new(program);
        command
            .args(args)
            .envs(variables.iter().map(|(key, value)| (key, value)))
            .envs(engine.environment.iter().copied())
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if without_key && let Some(key) = engine.key_variable {
            command.env_remove(key);
        }
        crate::terminal::own_process_group(&mut command);
        let mut child = command.spawn()?;
        let tree = crate::terminal::GroupGuard::new(child.id());
        let missing = || std::io::Error::other("the engine's pipes were not opened");
        let stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take().ok_or_else(missing)?;
        let mut connection = Self::over(stdin, stdout, spawner);
        let last_words = Arc::clone(&connection.last_words);
        connection.tasks.push(spawner.spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::debug!(target: "sovra::code::engine", line = %line, "engine said");
                let mut kept = lock(&last_words);
                if kept.len() == LAST_WORDS {
                    kept.pop_front();
                }
                kept.push_back(line.chars().take(300).collect());
            }
        }));
        connection.program = Some((child, tree));
        Ok(connection)
    }

    /// Speaks the protocol over a pair of pipes.
    fn over(
        mut stdin: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
        stdout: impl AsyncRead + Unpin + Send + 'static,
        spawner: &tokio::runtime::Handle,
    ) -> Self {
        let (outgoing, lines) = async_channel::unbounded::<String>();
        let writer = spawner.spawn(async move {
            while let Ok(line) = lines.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });

        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Reply>>>> = Arc::default();
        let answered = Arc::new(tokio::sync::Notify::new());
        let listener: Arc<Mutex<Option<async_channel::Sender<Incoming>>>> = Arc::default();
        let ended = Arc::new(AtomicBool::new(false));
        let reader = spawner.spawn({
            let (pending, answered, listener, ended) = (
                Arc::clone(&pending),
                Arc::clone(&answered),
                Arc::clone(&listener),
                Arc::clone(&ended),
            );
            let outgoing = outgoing.clone();
            async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    match acp::parse_line(&line) {
                        Some(Incoming::Response { id, result }) => {
                            if let Some(reply) = lock(&pending).remove(&id) {
                                let _ = reply.send(result);
                            }
                            answered.notify_waiters();
                        }
                        Some(message) => {
                            let listening = lock(&listener).clone();
                            let delivered = listening
                                .is_some_and(|listener| listener.try_send(message.clone()).is_ok());
                            // Nobody is listening: an engine that asked something
                            // must still be answered, or it waits for ever.
                            if !delivered && let Incoming::Request { id, method, .. } = message {
                                let _ = outgoing.try_send(acp::unsupported(&id, &method));
                            }
                        }
                        None => {}
                    }
                }
                // The program ended: nothing waiting will be answered. Marked
                // while the list is held, so a request is either cleared here or
                // sees the mark and is never added.
                {
                    let mut waiting = lock(&pending);
                    ended.store(true, Ordering::Release);
                    waiting.clear();
                }
                answered.notify_waiters();
                lock(&listener).take();
            }
        });

        Self {
            outgoing,
            pending,
            answered,
            ended,
            listener,
            last_words: Arc::default(),
            next_id: AtomicU64::new(1),
            tasks: vec![writer, reader],
            program: None,
        }
    }

    fn send(&self, line: String) {
        let _ = self.outgoing.try_send(line);
    }

    /// Whether the program is still there to answer.
    fn alive(&self) -> bool {
        !self.ended.load(Ordering::Acquire)
    }

    /// Sends a request and returns its number and where its answer arrives. Once
    /// the program has ended the answer fails at once: a request left waiting on a
    /// pipe nobody reads would keep its agent "working" for ever.
    fn ask(&self, build: impl FnOnce(u64) -> String) -> (u64, oneshot::Receiver<Reply>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, answer) = oneshot::channel();
        {
            let mut waiting = lock(&self.pending);
            if !self.alive() {
                // Dropping `reply` is what tells the caller the program ended.
                return (id, answer);
            }
            waiting.insert(id, reply);
        }
        self.send(build(id));
        (id, answer)
    }

    async fn request(
        &self,
        build: impl FnOnce(u64) -> String,
        within: Duration,
    ) -> Result<Value, Failure> {
        let (id, answer) = self.ask(build);
        match tokio::time::timeout(within, answer).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(error))) => Err(Failure::Refused(error)),
            Ok(Err(_)) => Err(Failure::Ended(self.last_words())),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(Failure::Slow)
            }
        }
    }

    /// Waits until request `id` has been answered (or the program ended).
    async fn settled(&self, id: u64, within: Duration) -> bool {
        tokio::time::timeout(within, async {
            loop {
                let waiting = self.answered.notified();
                if !lock(&self.pending).contains_key(&id) {
                    return;
                }
                waiting.await;
            }
        })
        .await
        .is_ok()
    }

    fn last_words(&self) -> String {
        lock(&self.last_words)
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .cloned()
            .unwrap_or_default()
    }
}

/// Why a request to the engine got no result.
enum Failure {
    Refused(RpcError),
    /// The program ended; its last line of error output, if it said anything.
    Ended(String),
    Slow,
}

impl Failure {
    fn message(self, engine: &CodeEngine, doing: &str) -> String {
        match self {
            Self::Refused(error) if error.needs_sign_in() => engine.sign_in_hint.to_owned(),
            Self::Refused(error) if error.out_of_credit() => format!(
                "Your {} account has run out of credit, so it couldn't {doing}. Add credit to that account, or start a new session with another helper.",
                engine.name
            ),
            Self::Refused(error) => format!("{} couldn't {doing}: {}", engine.name, error.message),
            Self::Ended(words) if words.is_empty() => {
                format!("{} stopped before it could {doing}.", engine.name)
            }
            Self::Ended(words) => {
                format!("{} stopped before it could {doing}: {words}", engine.name)
            }
            Self::Slow => format!("{} took too long to {doing}.", engine.name),
        }
    }
}

/// What a request needs from the project it runs in.
pub(super) struct Turn {
    pub(super) shared: Arc<Shared>,
    pub(super) events: Events,
    pub(super) mode: PermissionMode,
    pub(super) os: HostOs,
    /// Said before the request: what the person chose in Sovra (language, board)
    /// and, for an engine that has just joined, what was done so far.
    pub(super) context: Option<String>,
    pub(super) prompt: String,
    /// Where a name the engine gives the conversation is sent.
    pub(super) named: async_channel::Sender<String>,
}

/// One project's conversation with an engine.
pub(super) struct EngineSession {
    pub(super) engine: &'static CodeEngine,
    connection: Connection,
    /// The engine's own id for the conversation, saved so it can be reopened.
    pub(super) session: String,
    modes: Vec<String>,
    mode: Mutex<Option<String>>,
    fold: Mutex<Fold>,
    /// The request number of a prompt that was stopped and may not have been
    /// answered yet.
    open_prompt: Mutex<Option<u64>>,
    /// Permission questions the engine is waiting on, to end if the request stops.
    asking: Mutex<Vec<Value>>,
    /// Whether this conversation was reopened, so it already knows the project.
    pub(super) resumed: bool,
    /// Whether the engine took its ask-first command, when it has one.
    asks_first: bool,
    /// Where the engine's own settings are looked for (see [`Self::own_rules_allow`]).
    folder: std::path::PathBuf,
    home: Option<std::path::PathBuf>,
    /// Whether the engine took Sovra's tool server, so it can search what Sovra
    /// remembers and reach the other agents.
    pub(super) tools: bool,
}

impl std::fmt::Debug for EngineSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineSession")
            .field("engine", &self.engine.id)
            .field("resumed", &self.resumed)
            .finish_non_exhaustive()
    }
}

/// What starting an engine needs.
pub(super) struct Start<'a> {
    pub(super) engine: &'static CodeEngine,
    pub(super) folder: &'a str,
    pub(super) environment: Option<&'a LoginEnvironment>,
    /// A conversation saved with the project, to reopen if the engine can.
    pub(super) resume: Option<&'a str>,
    pub(super) servers: &'a [ToolServer],
    pub(super) spawner: &'a tokio::runtime::Handle,
    pub(super) version: &'a str,
    /// The person's home folder, for helpers installed since Sovra started.
    pub(super) home: Option<&'a std::path::Path>,
    /// Start without the engine's pay-as-you-go key, so its plan sign-in is used.
    pub(super) without_key: bool,
    /// The run's mark ([`super::leftovers`]): what the engine starts carries it too.
    pub(super) mark: Option<(OsString, OsString)>,
}

/// A project's running program, kept between requests.
pub(super) type Slot = Mutex<Option<Arc<EngineSession>>>;

/// The program the next request goes to: the kept one, when it belongs to the
/// chosen helper and is still running. With none, the caller starts the program
/// (again) and reopens the conversation saved with the project. An ended one is
/// left in place until then: Undo still needs to know this project's requests
/// were another helper's.
pub(super) fn running(slot: &Slot, chosen: &CodeEngine) -> Option<Arc<EngineSession>> {
    lock(slot)
        .clone()
        .filter(|running| running.engine.id == chosen.id && running.alive())
}

impl EngineSession {
    /// Whether the helper's program is still running. One that has ended (it
    /// crashed, or was closed from outside Sovra) answers nothing more.
    pub(super) fn alive(&self) -> bool {
        self.connection.alive()
    }

    /// Starts the engine's program and opens (or reopens) a conversation in the
    /// project folder. Also returns the choices the engine offers for itself.
    pub(super) async fn start(
        start: Start<'_>,
    ) -> Result<(Self, Vec<sovra_core::code::engine::EngineOption>), String> {
        let engine = start.engine;
        let path = search_path(start.environment, start.home).await;
        let found = tokio::task::spawn_blocking(move || launch(engine, path.as_ref()))
            .await
            .ok()
            .flatten();
        let Some((program, args)) = found else {
            return Err(engine.missing_words(cfg!(windows)));
        };
        let mut variables = match start.environment {
            Some(environment) => environment.variables().await,
            None => Vec::new(),
        };
        variables.extend(start.mark.clone());
        let connection = Connection::spawn(
            &program,
            args,
            start.folder,
            &variables,
            engine,
            start.without_key,
            start.spawner,
        )
        .map_err(|error| format!("{} couldn't start: {error}", engine.name))?;
        Self::open(connection, &start).await
    }

    /// Greets a connected engine and opens (or reopens) the conversation.
    async fn open(
        connection: Connection,
        start: &Start<'_>,
    ) -> Result<(Self, Vec<sovra_core::code::engine::EngineOption>), String> {
        let engine = start.engine;
        let hello = Hello::read(
            &connection
                .request(|id| acp::initialize(id, start.version), START_TIMEOUT)
                .await
                .map_err(|failure| failure.message(engine, "start"))?,
        );
        if hello.protocol != acp::PROTOCOL_VERSION {
            return Err(format!(
                "This version of {} speaks a newer language than Sovra knows. Update Sovra, then try again.",
                engine.name
            ));
        }
        // Tool servers reach the engine over HTTP; one that cannot take them
        // still codes, just without what Sovra remembers.
        let servers = if hello.http_tools { start.servers } else { &[] };
        let reopened = match start.resume.filter(|_| hello.loads_sessions) {
            Some(session) => connection
                .request(
                    |id| acp::load_session(id, session, start.folder, servers),
                    SESSION_TIMEOUT,
                )
                .await
                .ok()
                .map(|result| (session.to_owned(), acp::Opened::read(&result))),
            None => None,
        };
        let resumed = reopened.is_some();
        let (session, mut opened) = if let Some(reopened) = reopened {
            reopened
        } else {
            {
                let opened = acp::Opened::read(
                    &connection
                        .request(
                            |id| acp::new_session(id, start.folder, servers),
                            SESSION_TIMEOUT,
                        )
                        .await
                        .map_err(|failure| failure.message(engine, "open this project"))?,
                );
                (opened.session.clone(), opened)
            }
        };
        if session.is_empty() {
            return Err(format!("{} didn't open a conversation.", engine.name));
        }
        opened
            .options
            .retain(|option| engine.offers_option(&option.id));
        // An engine set to act without asking is told to ask in this conversation.
        // Nobody listens yet, so whatever it says in reply is not shown.
        let mut asks_first = false;
        if let Some(command) = engine.ask_first_command {
            asks_first = connection
                .request(
                    |id| acp::prompt(id, &session, None, command),
                    SESSION_TIMEOUT,
                )
                .await
                .is_ok();
            if !asks_first {
                tracing::warn!(
                    engine = engine.id,
                    "engine did not take the ask-first command"
                );
            }
        }
        Ok((
            Self {
                engine,
                connection,
                session,
                modes: opened.modes,
                mode: Mutex::new(opened.mode),
                fold: Mutex::new(Fold::new(start.folder)),
                open_prompt: Mutex::new(None),
                asking: Mutex::new(Vec::new()),
                resumed,
                asks_first,
                folder: std::path::PathBuf::from(start.folder),
                home: start.home.map(std::path::Path::to_path_buf),
                tools: !servers.is_empty(),
            },
            opened.options,
        ))
    }

    /// Changes one of the engine's own choices and returns the choices as they
    /// stand afterwards.
    pub(super) async fn set_option(
        &self,
        option: &str,
        value: &str,
    ) -> Result<Vec<sovra_core::code::engine::EngineOption>, String> {
        if !self.engine.offers_option(option) {
            return Err(
                "Use the project's permission setting to change how this helper works.".to_owned(),
            );
        }
        let result = self
            .connection
            .request(
                |id| acp::set_option(id, &self.session, option, value),
                SESSION_TIMEOUT,
            )
            .await
            .map_err(|failure| failure.message(self.engine, "change that"))?;
        let mut options = acp::options(&result);
        options.retain(|option| self.engine.offers_option(&option.id));
        Ok(options)
    }

    /// Tells the engine about a mode the person picked while it works. The protocol
    /// lets a client change the mode at any time, and the engine's own mode decides
    /// whether it asks Sovra at all, so this is not held for the next request.
    pub(super) async fn follow_mode(&self, mode: PermissionMode, careful: bool) {
        if let Err(message) = self.match_mode(mode, careful).await {
            tracing::warn!(engine = self.engine.id, %message, "engine did not take the new mode");
        }
    }

    /// Puts the engine in the working mode that matches Sovra's permission setting.
    /// After an interruption (`careful`) the engine must ask before every change: it
    /// is put in its asking mode, and when that cannot be done the request is refused.
    /// Auto has no careful turn: the person chose not to be asked.
    async fn match_mode(&self, mode: PermissionMode, careful: bool) -> Result<(), String> {
        let careful = careful && mode != PermissionMode::Auto;
        let required = self.engine.required_mode(mode);
        let wanted = if careful {
            let asked = self.engine.ask_first(&self.modes, mode, self.asks_first);
            if asked != AskFirst::Unavailable && self.own_rules_allow().await {
                return Err(self.engine.own_rules_words());
            }
            match asked {
                AskFirst::Mode(id) => id,
                AskFirst::Settled => return Ok(()),
                AskFirst::Unavailable => return Err(self.engine.not_careful_words()),
            }
        } else if let Some(required) = required {
            required.to_owned()
        } else {
            let Some(wanted) = engine_mode(&self.modes, mode).map(str::to_owned) else {
                return Ok(());
            };
            if lock(&self.mode).as_deref() == Some(wanted.as_str()) {
                return Ok(());
            }
            wanted
        };
        // Set again even when it seems to be on already: the engine could have moved
        // itself since it last said.
        let changed = self
            .connection
            .request(
                |id| acp::set_mode(id, &self.session, &wanted),
                SESSION_TIMEOUT,
            )
            .await
            .is_ok();
        if changed {
            *lock(&self.mode) = Some(wanted);
        } else if careful {
            tracing::warn!(engine = self.engine.id, "engine would not ask first");
            return Err(self.engine.not_careful_words());
        } else if required.is_some() {
            return Err(format!(
                "{} couldn't switch to the requested permission mode. Update the helper and try again.",
                self.engine.name
            ));
        } else {
            tracing::warn!(engine = self.engine.id, "engine kept its own working mode");
        }
        Ok(())
    }

    /// Whether the engine's own settings let a step run without asking, even in its
    /// asking mode. A file that can't be read counts: Sovra can't tell.
    async fn own_rules_allow(&self) -> bool {
        const MOST: u64 = 1024 * 1024;
        let files = self
            .engine
            .own_rule_files(&self.folder, self.home.as_deref());
        let engine = self.engine;
        tokio::task::spawn_blocking(move || {
            files.iter().any(|file| {
                use std::io::Read as _;
                let mut text = String::new();
                match std::fs::File::open(file)
                    .and_then(|opened| opened.take(MOST).read_to_string(&mut text))
                {
                    Ok(_) => engine.lets_run_unasked(&text),
                    Err(error) => !matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ),
                }
            })
        })
        .await
        .unwrap_or(true)
    }

    /// Runs one request to its end, sending what the engine does as Code events.
    /// Dropping the returned future (Stop) tells the engine to stop.
    pub(super) async fn run(&self, turn: Turn) -> Result<(), String> {
        // A request stopped a moment ago must be answered before the next starts.
        let stopped = lock(&self.open_prompt).take();
        if let Some(id) = stopped
            && !self.connection.settled(id, SETTLE_TIMEOUT).await
        {
            return Err(format!(
                "{} is still stopping the last request. Try again in a moment.",
                self.engine.name
            ));
        }
        self.match_mode(turn.mode, turn.shared.careful()).await?;

        let (updates, incoming) = async_channel::unbounded();
        *lock(&self.connection.listener) = Some(updates);
        let (id, mut answer) = self
            .connection
            .ask(|id| acp::prompt(id, &self.session, turn.context.as_deref(), &turn.prompt));
        let mut guard = Running {
            session: self,
            turn: &turn,
            prompt: Some(id),
        };

        let mut cards = FuturesUnordered::new();
        let result = loop {
            tokio::select! {
                // Updates are read before the answer that follows them.
                biased;
                Ok(message) = incoming.recv() => {
                    if let Some(card) = self.receive(&turn, message) {
                        cards.push(card);
                    }
                }
                Some((request, ask, answer)) = cards.next(), if !cards.is_empty() => {
                    self.answered(&turn, &request, &ask, &answer).await;
                }
                result = &mut answer => break result,
            }
        };
        // Whatever arrived with the answer.
        while let Ok(message) = incoming.try_recv() {
            drop(self.receive(&turn, message));
        }
        guard.prompt = None;
        drop(guard);
        match result {
            Ok(Ok(result)) => {
                self.settle(&turn, CallState::Done);
                acp::stop_notice(&result).map_or(Ok(()), Err)
            }
            Ok(Err(error)) => {
                self.settle(&turn, CallState::Failed);
                Err(Failure::Refused(error).message(self.engine, "finish this request"))
            }
            Err(_) => {
                self.settle(&turn, CallState::Failed);
                Err(Failure::Ended(self.connection.last_words())
                    .message(self.engine, "finish this request"))
            }
        }
    }

    fn emit(turn: &Turn, event: CodeEvent) {
        // Unbounded: never blocks, safe from drop paths.
        let _ = turn.events.try_send(Event::Code(event));
    }

    fn show(turn: &Turn, call: sovra_core::code::CodeCall) {
        Self::emit(
            turn,
            CodeEvent::Call {
                session_id: turn.shared.session_id.clone(),
                call,
            },
        );
    }

    fn settle(&self, turn: &Turn, state: CallState) {
        let open = lock(&self.fold).finish(state);
        for call in open {
            Self::show(turn, call);
        }
    }

    /// Handles one message from the engine. A permission question that needs the
    /// person returns the wait for their answer.
    fn receive(
        &self,
        turn: &Turn,
        message: Incoming,
    ) -> Option<impl Future<Output = (Value, PermissionAsk, CodeAnswer)> + use<>> {
        let session_id = &turn.shared.session_id;
        match message {
            Incoming::Notification { method, params } if method == "session/update" => {
                let update = params.get("update")?;
                let steps = lock(&self.fold).apply(update);
                for step in steps {
                    match step {
                        Step::Text(text) => Self::emit(
                            turn,
                            CodeEvent::Delta {
                                session_id: session_id.clone(),
                                thinking: false,
                                text,
                            },
                        ),
                        Step::Thinking(text) => Self::emit(
                            turn,
                            CodeEvent::Delta {
                                session_id: session_id.clone(),
                                thinking: true,
                                text,
                            },
                        ),
                        Step::Call(call) => Self::show(turn, *call),
                        Step::Todos(items) => Self::emit(
                            turn,
                            CodeEvent::Todos {
                                session_id: session_id.clone(),
                                items,
                            },
                        ),
                        Step::Title(title) => {
                            let _ = turn.named.try_send(title);
                        }
                        Step::Options(mut options) => {
                            options.retain(|option| self.engine.offers_option(&option.id));
                            Self::emit(
                                turn,
                                CodeEvent::EngineOptions {
                                    session_id: session_id.clone(),
                                    options,
                                },
                            );
                        }
                    }
                }
                None
            }
            Incoming::Request { id, method, params } if method == "session/request_permission" => {
                let Some(ask) = lock(&self.fold).permission(&params) else {
                    self.connection.send(acp::permission_cancelled(&id));
                    return None;
                };
                self.judge(turn, id, ask)
            }
            Incoming::Request { id, method, .. } => {
                self.connection.send(acp::unsupported(&id, &method));
                None
            }
            // A maker's private notices and anything newer than this client.
            Incoming::Notification { .. } | Incoming::Response { .. } => None,
        }
    }

    /// Answers a permission question from Sovra's rules, or puts up the card.
    fn judge(
        &self,
        turn: &Turn,
        request: Value,
        ask: PermissionAsk,
    ) -> Option<impl Future<Output = (Value, PermissionAsk, CodeAnswer)> + use<>> {
        let context = CheckContext {
            mode: *lock(&turn.shared.mode),
            sandboxed: false,
            os: turn.os,
        };
        // A step Sovra cannot judge asks, except in Auto, which never asks.
        let mut verdict = if ask.actions.is_empty() && context.mode != PermissionMode::Auto {
            Decision::Ask(sovra_core::code::AskReason::Mode)
        } else {
            Decision::Allow
        };
        let mut about = ask.actions.first();
        for action in &ask.actions {
            match turn.shared.decision(action, context) {
                deny @ Decision::Deny(_) => {
                    verdict = deny;
                    about = Some(action);
                    break;
                }
                asks @ Decision::Ask(_) if verdict == Decision::Allow => {
                    verdict = asks;
                    about = Some(action);
                }
                Decision::Ask(_) | Decision::Allow => {}
            }
        }
        let call_id = ask.call.call_id.clone();
        match verdict {
            // Looking changes nothing, so nothing has to be noted first.
            Decision::Allow if !sovra_core::code::unfinished::can_change(ask.call.kind) => {
                self.reply(&request, &ask, &CodeAnswer::Allow);
                if let Some(call) = lock(&self.fold).asking(&call_id, None) {
                    Self::show(turn, call);
                }
                None
            }
            Decision::Allow => {
                lock(&self.asking).push(request.clone());
                Some(Self::waited(request, ask, None))
            }
            Decision::Deny(reason) => {
                self.reply(&request, &ask, &CodeAnswer::Decline);
                let note = Some(deny_note(reason).to_owned());
                if let Some(call) = lock(&self.fold).refuse(&call_id, CallState::Refused, note) {
                    Self::show(turn, call);
                }
                None
            }
            Decision::Ask(reason) => {
                // A step Sovra cannot judge waits for the person whatever the mode.
                let recheck = (!ask.actions.is_empty()).then(|| super::turn::Recheck {
                    actions: ask.actions.clone(),
                    agent: None,
                    os: turn.os,
                });
                let answer = turn
                    .shared
                    .wait_for(&call_id, about.and_then(proposal), recheck);
                if let Some(call) =
                    lock(&self.fold).asking(&call_id, Some(&ask_note(reason, turn.shared.mode())))
                {
                    Self::show(turn, call);
                }
                lock(&self.asking).push(request.clone());
                Some(Self::waited(request, ask, Some(answer)))
            }
        }
    }

    /// The person's answer, or Allow where none is needed.
    async fn waited(
        request: Value,
        ask: PermissionAsk,
        answer: Option<oneshot::Receiver<CodeAnswer>>,
    ) -> (Value, PermissionAsk, CodeAnswer) {
        let answer = match answer {
            Some(answer) => answer.await.unwrap_or(CodeAnswer::Decline),
            None => CodeAnswer::Allow,
        };
        (request, ask, answer)
    }

    /// The person, or a rule, answered a card. An allowed step is noted as running
    /// before the engine hears of it, so the record never says it did not run when it
    /// did.
    async fn answered(
        &self,
        turn: &Turn,
        request: &Value,
        ask: &PermissionAsk,
        answer: &CodeAnswer,
    ) {
        let call_id = &ask.call.call_id;
        // The rules or the mode may have changed while the card was open (switching
        // to Auto answers open cards): an approval never overrides a refusal.
        let refused = match answer {
            CodeAnswer::Allow | CodeAnswer::AllowEdits | CodeAnswer::AllowAlways => {
                Self::refusal(turn, ask)
            }
            CodeAnswer::Decline | CodeAnswer::Instead(_) => None,
        };
        let call = match (answer, refused) {
            (_, Some(reason)) => lock(&self.fold).refuse(
                call_id,
                CallState::Refused,
                Some(deny_note(reason).to_owned()),
            ),
            (CodeAnswer::Allow | CodeAnswer::AllowEdits | CodeAnswer::AllowAlways, None) => {
                lock(&self.fold).asking(call_id, None)
            }
            (CodeAnswer::Decline, None) => {
                lock(&self.fold).refuse(call_id, CallState::Declined, None)
            }
            (CodeAnswer::Instead(message), None) => {
                lock(&self.fold).refuse(call_id, CallState::Declined, Some(message.clone()))
            }
        };
        let answer = if refused.is_some() {
            &CodeAnswer::Decline
        } else {
            answer
        };
        let runs = call.as_ref().is_some_and(|call| !call.state.settled());
        if let Some(call) = call {
            Self::show(turn, call);
        }
        if runs {
            turn.events
                .write_record_or_warn(&turn.shared.session_id)
                .await;
        }
        lock(&self.asking).retain(|waiting| waiting != request);
        self.reply(request, ask, answer);
    }

    /// Why the session's rules, as they are now, refuse a step, if they do.
    fn refusal(turn: &Turn, ask: &PermissionAsk) -> Option<sovra_core::code::DenyReason> {
        let context = CheckContext {
            mode: *lock(&turn.shared.mode),
            sandboxed: false,
            os: turn.os,
        };
        ask.actions
            .iter()
            .find_map(|action| match turn.shared.decision(action, context) {
                Decision::Deny(reason) => Some(reason),
                Decision::Ask(_) | Decision::Allow => None,
            })
    }

    fn reply(&self, request: &Value, ask: &PermissionAsk, answer: &CodeAnswer) {
        self.connection.send(match ask.option(answer) {
            Some(option) => acp::permission_selected(request, option),
            // The engine offered no way to say this; ending the question is the
            // one answer that never lets the step run.
            None => acp::permission_cancelled(request),
        });
    }
}

/// A request in flight. Dropped early (Stop, shutdown), it tells the engine to
/// stop, takes down the cards and settles the rows still open.
struct Running<'a> {
    session: &'a EngineSession,
    turn: &'a Turn,
    prompt: Option<u64>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        lock(&self.session.connection.listener).take();
        let Some(prompt) = self.prompt else {
            return;
        };
        // The protocol asks that open questions are ended before the stop.
        for request in lock(&self.session.asking).drain(..) {
            self.session
                .connection
                .send(acp::permission_cancelled(&request));
        }
        self.session
            .connection
            .send(acp::cancel(&self.session.session));
        *lock(&self.session.open_prompt) = Some(prompt);
        self.session.settle(self.turn, CallState::Failed);
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
