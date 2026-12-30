//! Programs on this computer that speak MCP over their input and output.
//!
//! Each program gets its own task, so a slow or stuck program never holds up
//! another service. The program runs in its own process group (Unix) and is
//! stopped with everything it started when it is paused, removed, or Sovra
//! quits. The last lines it printed to its error output are kept so the screen
//! can say what went wrong in its own words.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::process::Stdio;
use std::time::Duration;

use async_channel::Sender;
use futures::StreamExt as _;
use futures::stream::FuturesUnordered;
use rmcp::ServiceExt as _;
use rmcp::model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation};
use rmcp::service::ServiceError;
use rmcp::transport::TokioChildProcess;
use serde_json::{Value, json};
use sovra_core::mcp::{McpToolInfo, ToolList, parse_tool_list_bounded};
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, BufReader};
use tokio::sync::{Mutex, oneshot};

/// First start may download the program (`npx -y`), which can take a while.
const START_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// A program that is running says what it offers at once.
const LIST_TIMEOUT: Duration = Duration::from_secs(20);
/// How often an idle connection is checked for a program that quit by itself.
const HEALTH_EVERY: Duration = Duration::from_secs(3);
/// Error-output lines kept for the "what went wrong" message.
const STDERR_LINES: usize = 12;
const STDERR_LINE_BYTES: usize = 300;
/// Most of one error-output line read into memory; the rest of it is skipped.
const STDERR_READ_BYTES: u64 = 4 * 1024;
/// Tool calls one program answers at the same time; more wait their turn.
const CALLS_AT_ONCE: usize = 8;

/// What to start. `private_env` values come from the keychain.
pub(super) struct ProgramSpec {
    pub id: String,
    /// Which start of this service this is. It comes back with every update, so
    /// news from a program that was since replaced is not taken for the new one's.
    pub generation: u64,
    pub program: String,
    pub args: Vec<String>,
    pub private_env: Vec<(String, String)>,
    pub working_dir: Option<String>,
    pub startup_timeout: Option<Duration>,
    /// The login shell's environment, so `npx`/`uvx` installed through shell
    /// profiles are found. `None` inherits the app's own environment.
    pub environment: Option<crate::terminal::LoginEnvironment>,
}

/// News from a program task to the MCP actor.
#[derive(Debug)]
pub(super) enum ProgramUpdate {
    Connected {
        id: String,
        generation: u64,
        server_name: Option<String>,
        tools: Vec<McpToolInfo>,
        /// Tools Sovra did not keep (see `parse_tool_list_bounded`).
        left_out: Vec<String>,
    },
    /// It could not start, or it stopped by itself. `detail` is its last words.
    Stopped {
        id: String,
        generation: u64,
        detail: String,
    },
}

/// What came of one tool call.
#[derive(Debug, PartialEq)]
pub(super) enum Heard {
    /// The program's reply, as `{"result": …}` or `{"error": …}`.
    Reply(Value),
    /// The program was not running, so it was told nothing.
    NothingSent,
    /// It was told, and did not answer in time or stopped.
    NoAnswer,
}

/// The questions a program was not asked yet. Whoever waits holds the other end, so what
/// is left in here when the program ends has to be answered, or they would wait on.
struct Questions(async_channel::Receiver<Request>);

impl Drop for Questions {
    fn drop(&mut self) {
        self.0.close();
        while let Ok(request) = self.0.try_recv() {
            match request {
                Request::Call { reply, .. } => {
                    let _ = reply.send(Heard::NothingSent);
                }
                Request::List { reply } => {
                    let _ = reply.send(None);
                }
            }
        }
    }
}

enum Request {
    Call {
        tool: String,
        arguments: Value,
        within: Duration,
        reply: oneshot::Sender<Heard>,
    },
    List {
        reply: oneshot::Sender<Option<Vec<McpToolInfo>>>,
    },
}

/// A running program. Dropping it stops the program and its children.
pub(super) struct ProgramHandle {
    /// The start this handle belongs to (see [`ProgramSpec::generation`]).
    pub(super) generation: u64,
    requests: Sender<Request>,
    task: tokio::task::JoinHandle<()>,
}

impl ProgramHandle {
    /// A way to ask this start of the program things, for a task of its own.
    pub(super) fn line(&self) -> ProgramLine {
        ProgramLine {
            requests: self.requests.clone(),
        }
    }
}

/// Asks a running program things. It keeps nothing running.
#[derive(Clone)]
pub(super) struct ProgramLine {
    requests: Sender<Request>,
}

impl ProgramLine {
    /// Calls one tool. Dropping this tells the program that nobody waits any more.
    pub(super) async fn call(&self, tool: &str, arguments: Value, within: Duration) -> Heard {
        let (reply, answer) = oneshot::channel();
        let request = Request::Call {
            tool: tool.to_owned(),
            arguments,
            within,
            reply,
        };
        if self.requests.try_send(request).is_err() {
            return Heard::NothingSent;
        }
        answer.await.unwrap_or(Heard::NoAnswer)
    }

    /// What the program offers now.
    pub(super) async fn list(&self) -> Option<Vec<McpToolInfo>> {
        let (reply, answer) = oneshot::channel();
        self.requests.try_send(Request::List { reply }).ok()?;
        answer.await.ok().flatten()
    }
}

impl Drop for ProgramHandle {
    fn drop(&mut self) {
        // Aborting drops the task's guards, which stop the process group.
        self.task.abort();
    }
}

pub(super) fn start(
    spec: ProgramSpec,
    updates: Sender<super::Input>,
    handle: &tokio::runtime::Handle,
) -> ProgramHandle {
    let (requests, inbox) = async_channel::bounded(64);
    let generation = spec.generation;
    let task = handle.spawn(run(spec, Questions(inbox), updates));
    ProgramHandle {
        generation,
        requests,
        task,
    }
}

fn client_info() -> ClientConfig {
    ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("Sovra", env!("CARGO_PKG_VERSION")),
    )
}

/// Finds `name` on `PATH`; on Windows also tries `.exe`, `.cmd` and `.bat`
/// (`npx` is `npx.cmd` there and is not found without its extension).
pub(crate) fn resolve_program(name: &str, search_path: Option<&OsString>) -> OsString {
    if name.contains(['/', '\\']) {
        return OsString::from(name);
    }
    let extensions: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat", ".com"]
    } else {
        &[""]
    };
    search_path
        .into_iter()
        .flat_map(std::env::split_paths)
        .flat_map(|dir| {
            extensions
                .iter()
                .map(move |extension| dir.join(format!("{name}{extension}")))
        })
        .find(|candidate| candidate.is_file())
        .map_or_else(|| OsString::from(name), std::path::PathBuf::into_os_string)
}

async fn run(spec: ProgramSpec, inbox: Questions, updates: Sender<super::Input>) {
    let id = spec.id.clone();
    let generation = spec.generation;
    let (base_env, search_path) = match &spec.environment {
        Some(environment) => (
            environment.variables().await,
            environment.search_path().await,
        ),
        None => (Vec::new(), None),
    };
    let program = {
        let name = spec.program.clone();
        let path = search_path.clone();
        tokio::task::spawn_blocking(move || resolve_program(&name, path.as_ref()))
            .await
            .unwrap_or_else(|_| OsString::from(&spec.program))
    };
    let mut command = tokio::process::Command::new(&program);
    command
        .args(&spec.args)
        .envs(base_env.iter().map(|(key, value)| (key, value)))
        .envs(spec.private_env.iter().map(|(key, value)| (key, value)))
        .kill_on_drop(true);
    if let Some(dir) = &spec.working_dir {
        command.current_dir(dir);
    }
    crate::terminal::own_process_group(&mut command);
    let spawned = TokioChildProcess::builder(command)
        .stderr(Stdio::piped())
        .spawn();
    let (transport, stderr) = match spawned {
        Ok(parts) => parts,
        Err(error) => {
            tracing::warn!(service_id = %id, %error, "program did not start");
            let detail = if error.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "Couldn't find “{}” on this computer. Install it, or check the spelling.",
                    spec.program
                )
            } else {
                format!("The program couldn't start: {error}")
            };
            let _ = updates
                .send(super::Input::Program(ProgramUpdate::Stopped {
                    id,
                    generation,
                    detail,
                }))
                .await;
            return;
        }
    };
    let _tree = crate::terminal::GroupGuard::new(transport.id());
    let last_words = std::sync::Arc::new(Mutex::new(VecDeque::new()));
    if let Some(stderr) = stderr {
        let sink = std::sync::Arc::clone(&last_words);
        // Ends when the program closes its error output.
        #[expect(
            clippy::disallowed_methods,
            reason = "child of this owned program task; ends with the pipe"
        )]
        tokio::spawn(collect_stderr(stderr, sink));
    }

    let client = match tokio::time::timeout(
        spec.startup_timeout.unwrap_or(START_TIMEOUT),
        client_info().serve(transport),
    )
    .await
    {
        Ok(Ok(client)) => client,
        Ok(Err(error)) => {
            tracing::warn!(service_id = %id, %error, "program did not answer its first hello");
            return stopped(
                &updates,
                id,
                generation,
                &last_words,
                "The program started but didn't answer.",
            )
            .await;
        }
        Err(_) => {
            return stopped(
                &updates,
                id,
                generation,
                &last_words,
                "The program took too long to start.",
            )
            .await;
        }
    };
    let server_name = client
        .peer_info()
        .and_then(|info| info.server_info.as_ref().map(|server| server.name.clone()))
        .filter(|name| !name.trim().is_empty());
    let ToolList { tools, left_out } = list_tools(&client, &id, CALL_TIMEOUT)
        .await
        .unwrap_or_default();
    tracing::info!(
        service_id = %id,
        tools = tools.len(),
        left_out = left_out.len(),
        "program connected"
    );
    let _ = updates
        .send(super::Input::Program(ProgramUpdate::Connected {
            id: id.clone(),
            generation,
            server_name,
            tools,
            left_out,
        }))
        .await;

    let mut health = tokio::time::interval(HEALTH_EVERY);
    health.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let is_pi_server = spec
        .args
        .first()
        .is_some_and(|arg| arg == sovra_core::raspberry_pi::SERVER_FLAG);
    // Calls in flight. They are polled here beside the inbox and the health
    // check, so one slow tool holds up neither the next call nor the notice that
    // the program quit. Dropping one (the caller gave up, or this task ends)
    // tells the program to cancel that request.
    let mut calls = FuturesUnordered::new();
    loop {
        tokio::select! {
            request = inbox.0.recv(), if calls.len() < CALLS_AT_ONCE => {
                let Ok(request) = request else {
                    break;
                };
                let (client, id) = (&client, &id);
                calls.push(async move {
                    match request {
                        Request::Call { tool, arguments, within, mut reply } => {
                            let within = if is_pi_server && tool == "deploy_project" {
                                Duration::from_mins(30)
                            } else {
                                within
                            };
                            let heard = tokio::select! {
                                () = reply.closed() => return,
                                heard = call_tool(client, id, tool, arguments, within) => heard,
                            };
                            let _ = reply.send(heard);
                        }
                        Request::List { mut reply } => {
                            let listed = tokio::select! {
                                () = reply.closed() => return,
                                listed = list_tools(client, id, LIST_TIMEOUT) => listed,
                            };
                            let _ = reply.send(listed.map(|list| list.tools));
                        }
                    }
                });
            }
            Some(()) = calls.next(), if !calls.is_empty() => {}
            _ = health.tick() => {
                if client.is_transport_closed() || client.is_closed() {
                    drop(calls);
                    return stopped(
                        &updates,
                        id,
                        generation,
                        &last_words,
                        "The program stopped by itself.",
                    )
                    .await;
                }
            }
        }
    }
    drop(calls);
    // Paused or removed: close politely; the group guard ends any leftovers.
    let _ = tokio::time::timeout(Duration::from_secs(3), client.cancel()).await;
}

type Client = rmcp::service::RunningService<rmcp::RoleClient, ClientConfig>;

/// What the program offers. `None` when it did not say.
async fn list_tools(client: &Client, id: &str, within: Duration) -> Option<ToolList> {
    match tokio::time::timeout(within, client.list_all_tools()).await {
        Ok(Ok(tools)) => serde_json::to_value(&tools)
            .ok()
            .map(|tools| parse_tool_list_bounded(&json!({ "tools": tools }))),
        Ok(Err(error)) => {
            tracing::warn!(service_id = %id, %error, "program did not list its tools");
            None
        }
        Err(_) => None,
    }
}

/// Makes one call. A question the program asks meanwhile is declined by the client
/// itself (`rmcp`'s own answer when nobody else gives one).
async fn call_tool(
    client: &Client,
    id: &str,
    tool: String,
    arguments: Value,
    within: Duration,
) -> Heard {
    if client.is_transport_closed() || client.is_closed() {
        return Heard::NothingSent;
    }
    let mut params = CallToolRequestParams::new(tool);
    params.arguments = match arguments {
        Value::Object(map) => Some(map),
        _ => None,
    };
    match tokio::time::timeout(within, client.call_tool(params)).await {
        Ok(Ok(result)) => serde_json::to_value(&result).map_or(Heard::NoAnswer, |result| {
            Heard::Reply(json!({ "result": result }))
        }),
        Ok(Err(ServiceError::McpError(error))) => {
            tracing::warn!(service_id = %id, code = error.code.0, "program refused a tool call");
            Heard::Reply(json!({ "error": { "message": error.message } }))
        }
        Ok(Err(error)) => {
            tracing::warn!(service_id = %id, %error, "program tool call failed");
            Heard::NoAnswer
        }
        Err(_) => Heard::NoAnswer,
    }
}

async fn stopped(
    updates: &Sender<super::Input>,
    id: String,
    generation: u64,
    last_words: &Mutex<VecDeque<String>>,
    fallback: &str,
) {
    // Give the error-output reader a moment to catch the final lines.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let lines = last_words.lock().await;
    let detail = if lines.is_empty() {
        fallback.to_owned()
    } else {
        format!(
            "{fallback} It said: {}",
            lines.iter().cloned().collect::<Vec<_>>().join("\n")
        )
    };
    let _ = updates
        .send(super::Input::Program(ProgramUpdate::Stopped {
            id,
            generation,
            detail,
        }))
        .await;
}

/// Keeps the program's last error-output lines. It reads bytes, not text, and
/// keeps reading to the end whatever arrives: a byte that is not valid text or a
/// huge line must never make Sovra close the pipe, which would end a program
/// the next time it wrote to it.
async fn collect_stderr<R: AsyncRead + Unpin>(
    stderr: R,
    sink: std::sync::Arc<Mutex<VecDeque<String>>>,
) {
    let mut reader = BufReader::new(stderr);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let read = (&mut reader)
            .take(STDERR_READ_BYTES)
            .read_until(b'\n', &mut bytes)
            .await;
        if !matches!(read, Ok(length) if length > 0) {
            break;
        }
        // A line longer than the bound: the rest of it is read and dropped.
        if !bytes.ends_with(b"\n") && !skip_line(&mut reader).await {
            keep_line(&bytes, &sink).await;
            break;
        }
        keep_line(&bytes, &sink).await;
    }
}

/// Reads and drops up to the next line end. `false` at the end of the output.
async fn skip_line<R: AsyncBufRead + Unpin>(reader: &mut R) -> bool {
    loop {
        let Ok(buffer) = reader.fill_buf().await else {
            return false;
        };
        if buffer.is_empty() {
            return false;
        }
        let (used, found) = match buffer.iter().position(|byte| *byte == b'\n') {
            Some(index) => (index + 1, true),
            None => (buffer.len(), false),
        };
        reader.consume(used);
        if found {
            return true;
        }
    }
}

async fn keep_line(bytes: &[u8], sink: &Mutex<VecDeque<String>>) {
    let text = String::from_utf8_lossy(bytes);
    let line = text.trim();
    if line.is_empty() {
        return;
    }
    let mut kept: String = line.chars().take(STDERR_LINE_BYTES).collect();
    if kept.len() < line.len() {
        kept.push('…');
    }
    let mut buffer = sink.lock().await;
    if buffer.len() == STDERR_LINES {
        buffer.pop_front();
    }
    buffer.push_back(kept);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program can end between a question being put to it and being read. Whoever
    /// asked is told at once, and that nothing was sent.
    #[tokio::test]
    async fn what_a_program_was_never_asked_is_answered_when_it_ends() {
        let (requests, inbox) = async_channel::bounded(4);
        let inbox = Questions(inbox);
        let line = ProgramLine { requests };
        let asked = async {
            tokio::join!(
                line.call("write", json!({}), Duration::from_secs(60)),
                line.list()
            )
        };
        let ended = async {
            while inbox.0.len() < 2 {
                tokio::task::yield_now().await;
            }
            drop(inbox);
        };
        let ((called, listed), ()) =
            tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(asked, ended) })
                .await
                .expect("nobody is left waiting");
        assert_eq!(called, Heard::NothingSent);
        assert!(listed.is_none());
        assert_eq!(
            line.call("write", json!({}), Duration::from_secs(60)).await,
            Heard::NothingSent
        );
    }

    #[tokio::test]
    async fn error_output_is_read_to_the_end_whatever_it_holds() {
        let mut output = b"caf\xff broken text\n".to_vec();
        // One line with no end for a megabyte: bounded in memory, then skipped.
        output.extend(std::iter::repeat_n(b'x', 1024 * 1024));
        output.extend_from_slice(b"\n\nlast words\nno line end");
        let sink = std::sync::Arc::new(Mutex::new(VecDeque::new()));
        collect_stderr(output.as_slice(), std::sync::Arc::clone(&sink)).await;
        let lines: Vec<String> = sink.lock().await.iter().cloned().collect();
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!(lines[0], "caf\u{fffd} broken text");
        assert!(lines[1].starts_with("xxxx") && lines[1].chars().count() <= STDERR_LINE_BYTES + 1);
        assert_eq!(lines[2], "last words");
        assert_eq!(lines[3], "no line end");
    }
}
