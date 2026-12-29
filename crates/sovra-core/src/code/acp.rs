//! The Agent Client Protocol, as much of it as a Code project needs: the messages
//! Sovra sends to a coding engine, a tolerant reader for what comes back, and the
//! pure mapping from an engine's updates to the steps, changes, plans and approval
//! cards the Code page already shows for Sovra's own helper.
//!
//! The protocol is JSON-RPC 2.0, one message per line. Engines add fields and whole
//! private messages freely (`_x.ai/…`, `_meta`), so nothing here is decoded into a
//! closed shape: each reader takes the fields it knows and ignores the rest. The
//! runtime owns the process and the pipes; this module never does IO.

use serde_json::{Value, json};

use super::diff::FileChange;
use super::engine::{EngineChoice, EngineOption, MAX_ENGINE_CHOICES, MAX_ENGINE_OPTIONS};
use super::path::{ProjectPath, resolve};
use super::permissions::ToolAction;
use super::tools::{CodeToolRequest, MAX_TODOS, TodoItem, TodoStatus};
use super::turns::{
    CallKind, CallState, CodeAnswer, CodeCall, CodeEntry, CodeTranscript, output_tail,
};

/// The protocol's major version this client speaks.
pub const PROTOCOL_VERSION: u64 = 1;
/// A step's one-line label is clamped to this many characters.
pub const MAX_SUMMARY_CHARS: usize = 240;
/// Steps of one turn kept while it runs; an engine that opens more is refused more.
pub const MAX_OPEN_CALLS: usize = 512;
/// One line from an engine is read up to this size; a longer one is dropped.
pub const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

/// Sovra's own knowledge search, as engines name it once it is handed to them
/// (`mcp__sovra__search_knowledge`, `sovra__search_knowledge`).
const KNOWLEDGE_TOOL: &str = "search_knowledge";

/// Sign-in methods tried for one press of **Sign in**; an engine that lists more is
/// not asked about the rest.
pub const MAX_SIGN_IN_METHODS: usize = 4;

/// The JSON-RPC error an engine answers with when nobody is signed in.
const AUTH_REQUIRED: i64 = -32000;
/// JSON-RPC's code for "something went wrong in here".
const INTERNAL_ERROR: i64 = -32603;

/// A request failed, in the engine's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    /// The engine needs its sign-in before it will open a session.
    pub fn needs_sign_in(&self) -> bool {
        self.code == AUTH_REQUIRED
            || self.message.to_ascii_lowercase().contains("auth")
                && self.message.to_ascii_lowercase().contains("required")
    }

    /// The account the engine is signed in to has nothing left to spend.
    pub fn out_of_credit(&self) -> bool {
        let words = self.message.to_ascii_lowercase();
        words.contains("402") && words.contains("payment required")
    }
}

/// One line from the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// The answer to a request Sovra sent, by the number Sovra gave it.
    Response {
        id: u64,
        result: Result<Value, RpcError>,
    },
    /// The engine asks Sovra something and waits; `id` is echoed back as it came.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
}

/// "Internal error" tells a person nothing; the reason is then in the details.
fn error_words(error: &Value) -> &str {
    let message = text(error, "message").unwrap_or_default();
    if error.get("code").and_then(Value::as_i64) != Some(INTERNAL_ERROR) {
        return message;
    }
    let details = error.get("data");
    details
        .and_then(Value::as_str)
        .or_else(|| details.and_then(|details| text(details, "message")))
        .filter(|words| !words.trim().is_empty())
        .unwrap_or(message)
}

/// Reads one line. `None` for anything that is not a JSON-RPC message; engines
/// print the odd log line on the same pipe, and that must never end a session.
pub fn parse_line(line: &str) -> Option<Incoming> {
    let line = line.trim();
    if line.is_empty() || line.len() > MAX_LINE_BYTES {
        return None;
    }
    let mut message: Value = serde_json::from_str(line).ok()?;
    let object = message.as_object_mut()?;
    let id = object.remove("id").filter(|id| !id.is_null());
    let params = object.remove("params").unwrap_or(Value::Null);
    if let Some(Value::String(method)) = object.remove("method") {
        return Some(match id {
            Some(id) => Incoming::Request { id, method, params },
            None => Incoming::Notification { method, params },
        });
    }
    let id = id?.as_u64()?;
    if let Some(error) = object.remove("error") {
        return Some(Incoming::Response {
            id,
            result: Err(RpcError {
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error_words(&error).to_owned(),
            }),
        });
    }
    Some(Incoming::Response {
        id,
        result: Ok(object.remove("result").unwrap_or(Value::Null)),
    })
}

fn request(id: u64, method: &str, params: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

/// The first message: what Sovra is and what it can do for the engine. Sovra offers
/// no file or terminal service of its own, so the engine uses its own tools and
/// asks permission for them.
pub fn initialize(id: u64, version: &str) -> String {
    request(
        id,
        "initialize",
        &json!({
            "protocolVersion": PROTOCOL_VERSION,
            "clientCapabilities": {
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false,
            },
            "clientInfo": { "name": "sovra", "title": "Sovra", "version": version },
        }),
    )
}

/// A tool server handed to the engine for the session, reached over this computer's
/// loopback only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolServer {
    pub name: String,
    pub url: String,
    /// Sent as `Authorization`, so no other program on this computer can use it.
    pub bearer: String,
}

fn tool_servers(servers: &[ToolServer]) -> Value {
    servers
        .iter()
        .map(|server| {
            json!({
                "type": "http",
                "name": server.name,
                "url": server.url,
                "headers": [{
                    "name": "Authorization",
                    "value": format!("Bearer {}", server.bearer),
                }],
            })
        })
        .collect()
}

pub fn new_session(id: u64, folder: &str, servers: &[ToolServer]) -> String {
    request(
        id,
        "session/new",
        &json!({ "cwd": folder, "mcpServers": tool_servers(servers) }),
    )
}

/// Reopens a conversation the engine saved. It replays the old messages as updates
/// before it answers; Sovra already shows them, so the caller drops those.
pub fn load_session(id: u64, session: &str, folder: &str, servers: &[ToolServer]) -> String {
    request(
        id,
        "session/load",
        &json!({ "sessionId": session, "cwd": folder, "mcpServers": tool_servers(servers) }),
    )
}

pub fn authenticate(id: u64, method: &str) -> String {
    request(id, "authenticate", &json!({ "methodId": method }))
}

/// One request to the engine. `context` is said first when Sovra has something the
/// person did not type (their language, their board): never instructions that could
/// widen what the engine may do.
pub fn prompt(id: u64, session: &str, context: Option<&str>, text: &str) -> String {
    let mut blocks = Vec::new();
    if let Some(context) = context.filter(|context| !context.trim().is_empty()) {
        blocks.push(json!({ "type": "text", "text": context }));
    }
    blocks.push(json!({ "type": "text", "text": text }));
    request(
        id,
        "session/prompt",
        &json!({ "sessionId": session, "prompt": blocks }),
    )
}

pub fn set_mode(id: u64, session: &str, mode: &str) -> String {
    request(
        id,
        "session/set_mode",
        &json!({ "sessionId": session, "modeId": mode }),
    )
}

pub fn set_option(id: u64, session: &str, option: &str, value: &str) -> String {
    request(
        id,
        "session/set_config_option",
        &json!({ "sessionId": session, "configId": option, "value": value }),
    )
}

/// Stops the running request. A notification: the engine then answers the prompt
/// with the `cancelled` stop reason.
pub fn cancel(session: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": { "sessionId": session },
    })
    .to_string()
}

fn reply(id: &Value, result: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

/// Answers a permission request with one of the options the engine offered.
pub fn permission_selected(id: &Value, option: &str) -> String {
    reply(
        id,
        &json!({ "outcome": { "outcome": "selected", "optionId": option } }),
    )
}

/// Answers a permission request that Stop ended.
pub fn permission_cancelled(id: &Value) -> String {
    reply(id, &json!({ "outcome": { "outcome": "cancelled" } }))
}

/// Answers a request Sovra does not serve, so the engine is never left waiting.
pub fn unsupported(id: &Value, method: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32601, "message": format!("Sovra does not offer {method}.") },
    })
    .to_string()
}

/// What an engine said about itself in answer to [`initialize`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hello {
    pub protocol: u64,
    /// It can reopen a saved conversation ([`load_session`]).
    pub loads_sessions: bool,
    /// It accepts tool servers over HTTP, which is how it gets Sovra's knowledge.
    pub http_tools: bool,
    /// Sign-in methods it offers, by id.
    pub auth_methods: Vec<String>,
    /// Those of them the engine carries out itself when asked ([`authenticate`]),
    /// in the order it listed them: it opens its own sign-in page and waits. The
    /// other kinds need something Sovra does not have (a key in the environment) or
    /// a terminal the client runs, which Sovra does with the tool's own login
    /// command instead.
    pub sign_in_methods: Vec<String>,
}

impl Hello {
    pub fn read(result: &Value) -> Self {
        let capabilities = result.get("agentCapabilities");
        Self {
            protocol: result
                .get("protocolVersion")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            loads_sessions: capabilities
                .and_then(|c| c.get("loadSession"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            http_tools: capabilities
                .and_then(|c| c.get("mcpCapabilities"))
                .and_then(|c| c.get("http"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            auth_methods: list(result, "authMethods")
                .iter()
                .filter_map(|method| text(method, "id"))
                .map(str::to_owned)
                .collect(),
            sign_in_methods: list(result, "authMethods")
                .iter()
                .filter(|method| matches!(text(method, "type"), None | Some("agent")))
                .filter_map(|method| text(method, "id"))
                .map(str::to_owned)
                .take(MAX_SIGN_IN_METHODS)
                .collect(),
        }
    }
}

/// What an engine said about a session it opened or reopened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    /// Empty when a reopened session answered without repeating its id.
    pub session: String,
    /// Working modes it offers, by id, and the one it is in.
    pub modes: Vec<String>,
    pub mode: Option<String>,
    pub options: Vec<EngineOption>,
}

impl Opened {
    pub fn read(result: &Value) -> Self {
        let modes = result.get("modes");
        Self {
            session: text(result, "sessionId").unwrap_or_default().to_owned(),
            modes: modes
                .map(|modes| list(modes, "availableModes"))
                .unwrap_or_default()
                .iter()
                .filter_map(|mode| text(mode, "id"))
                .map(str::to_owned)
                .collect(),
            mode: modes
                .and_then(|modes| text(modes, "currentModeId"))
                .map(str::to_owned),
            options: options(result),
        }
    }
}

/// The select options in a `configOptions` list, bounded. Grouped choices are
/// flattened; any other kind of option is left out until Sovra can show it.
pub fn options(holder: &Value) -> Vec<EngineOption> {
    list(holder, "configOptions")
        .iter()
        .filter(|option| text(option, "type").is_none_or(|kind| kind == "select"))
        .filter_map(|option| {
            let mut choices = Vec::new();
            for choice in list(option, "options") {
                let nested = list(choice, "options");
                let flat = if nested.is_empty() {
                    std::slice::from_ref(choice)
                } else {
                    nested
                };
                for choice in flat {
                    if let Some(value) = text(choice, "value") {
                        choices.push(EngineChoice {
                            value: value.to_owned(),
                            name: clamp(text(choice, "name").unwrap_or(value), 80),
                            description: clamp(
                                text(choice, "description").unwrap_or_default(),
                                160,
                            ),
                        });
                    }
                }
            }
            choices.truncate(MAX_ENGINE_CHOICES);
            let id = text(option, "id")?;
            (!choices.is_empty()).then(|| EngineOption {
                id: id.to_owned(),
                name: clamp(text(option, "name").unwrap_or(id), 40),
                current: text(option, "currentValue").unwrap_or_default().to_owned(),
                choices,
            })
        })
        .take(MAX_ENGINE_OPTIONS)
        .collect()
}

/// Why a request ended, as the conversation should say it; `None` when it simply
/// finished. Stop is reported by whoever pressed it, not here.
pub fn stop_notice(result: &Value) -> Option<String> {
    match text(result, "stopReason").unwrap_or("end_turn") {
        "max_tokens" => {
            Some("The helper ran out of room for its reply. Ask it to continue.".into())
        }
        "max_turn_requests" => {
            Some("The helper reached its step limit for one request. Ask it to continue.".into())
        }
        "refusal" => Some("The helper declined this request.".into()),
        _ => None,
    }
}

/// Messages kept, and characters kept of each, when a project's conversation so far
/// is told to an engine that has just joined it.
const RECAP_MESSAGES: usize = 12;
const RECAP_MESSAGE_CHARS: usize = 600;

/// What was said in the project before this engine joined, so choosing another
/// helper part-way never means explaining everything again. `None` for a new
/// project. The engine has not seen the steps themselves, only the words.
pub fn recap(transcript: &CodeTranscript) -> Option<String> {
    let mut said: Vec<String> = transcript
        .entries
        .iter()
        .rev()
        .filter_map(|entry| match entry {
            CodeEntry::Prompt(text) if !text.trim().is_empty() => {
                Some(format!("Person: {}", clamp(text, RECAP_MESSAGE_CHARS)))
            }
            CodeEntry::Reply { text, .. } if !text.trim().is_empty() => {
                Some(format!("Helper: {}", clamp(text, RECAP_MESSAGE_CHARS)))
            }
            CodeEntry::Prompt(_)
            | CodeEntry::Reply { .. }
            | CodeEntry::Call(_)
            | CodeEntry::Notice { .. } => None,
        })
        .take(RECAP_MESSAGES)
        .collect();
    if said.is_empty() {
        return None;
    }
    said.reverse();
    Some(format!(
        "For context only: this is what the person and another coding helper said earlier in this project. The files already reflect that work; do not redo it.\n\n{}",
        said.join("\n\n")
    ))
}

/// Something an engine's update means for the Code page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Text(String),
    Thinking(String),
    /// A step appeared or changed; the whole row is sent each time.
    Call(Box<CodeCall>),
    Todos(Vec<TodoItem>),
    /// The engine named the conversation.
    Title(String),
    Options(Vec<EngineOption>),
}

/// An option on the engine's permission question.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PermissionOption {
    id: String,
    kind: String,
}

/// An engine asks whether it may run a step.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionAsk {
    /// The step as an approval card would show it, in state `Asking`.
    pub call: CodeCall,
    /// What Sovra's permission rules are asked about. Empty when the step names
    /// nothing Sovra can judge, which always asks.
    pub actions: Vec<ToolAction>,
    options: Vec<PermissionOption>,
}

impl PermissionAsk {
    /// The engine's option that carries out `answer`, if it offered one.
    /// "Always allow" falls back to allowing once: Sovra remembers the rule itself.
    pub fn option(&self, answer: &CodeAnswer) -> Option<&str> {
        let kinds: &[&str] = match answer {
            CodeAnswer::AllowAlways => &["allow_always", "allow_once"],
            CodeAnswer::Allow | CodeAnswer::AllowEdits => &["allow_once", "allow_always"],
            CodeAnswer::Decline | CodeAnswer::Instead(_) => &["reject_once", "reject_always"],
        };
        kinds.iter().find_map(|kind| {
            self.options
                .iter()
                .find(|option| option.kind == *kind)
                .map(|option| option.id.as_str())
        })
    }
}

/// What is known so far about one of the engine's steps. Engines send a step in
/// pieces: a bare id first, then its kind, title, change and output as they come.
#[derive(Debug, Clone, Default)]
struct Partial {
    id: String,
    kind: String,
    title: String,
    status: String,
    command: Option<String>,
    paths: Vec<String>,
    /// Every file the step changes, in the engine's order.
    changes: Vec<FileChange>,
    output: String,
    asking: Option<String>,
    refused: Option<(CallState, Option<String>)>,
    /// What the engine hands the step, for the person to read before allowing it.
    input: Option<Value>,
    /// The step is Sovra's own knowledge search, and what it looks for.
    knowledge: bool,
    query: Option<String>,
    /// The step is one of Sovra's own tools for talking to other agents.
    talk: Option<CodeToolRequest>,
}

/// One session's updates folded into Code page steps. Kept for the session, so a
/// step that outlives a request (a background command) still updates its own row.
#[derive(Debug, Clone)]
pub struct Fold {
    root: String,
    calls: Vec<Partial>,
}

impl Fold {
    /// `root` is the project folder, so paths are shown the way Sovra's own helper
    /// shows them: relative to the project.
    pub fn new(root: &str) -> Self {
        Self {
            root: root.to_owned(),
            calls: Vec::new(),
        }
    }

    /// Folds one `session/update` notification's `update` object.
    pub fn apply(&mut self, update: &Value) -> Vec<Step> {
        match text(update, "sessionUpdate").unwrap_or_default() {
            "agent_message_chunk" => chunk(update).map(Step::Text).into_iter().collect(),
            "agent_thought_chunk" => chunk(update).map(Step::Thinking).into_iter().collect(),
            "tool_call" | "tool_call_update" => self
                .merge(update)
                .map(|call| Step::Call(Box::new(call)))
                .into_iter()
                .collect(),
            "plan" => vec![Step::Todos(plan(update))],
            "session_info_update" => text(update, "title")
                .map(|title| clamp(title, 200))
                .filter(|title| !title.is_empty())
                .map(Step::Title)
                .into_iter()
                .collect(),
            "config_option_update" => vec![Step::Options(options(update))],
            // Anything else (commands, usage, a maker's private updates) is not
            // something the Code page shows.
            _ => Vec::new(),
        }
    }

    /// Folds a `session/request_permission` request's params into an approval card
    /// and what Sovra's rules should judge.
    pub fn permission(&mut self, params: &Value) -> Option<PermissionAsk> {
        let tool = params.get("toolCall")?;
        self.merge(tool)?;
        let id = text(tool, "toolCallId")?;
        let partial = self.calls.iter().find(|call| call.id == id)?;
        let mut call = self.row(partial);
        call.ask_about(&self.request(partial));
        Some(PermissionAsk {
            actions: self.actions(partial),
            call,
            options: list(params, "options")
                .iter()
                .filter_map(|option| {
                    Some(PermissionOption {
                        id: text(option, "optionId")?.to_owned(),
                        kind: text(option, "kind").unwrap_or_default().to_owned(),
                    })
                })
                .collect(),
        })
    }

    /// Marks a step as waiting on its approval card (`note` says why it asks) or,
    /// with `None`, as answered. Returns the row to show.
    pub fn asking(&mut self, call_id: &str, note: Option<&str>) -> Option<CodeCall> {
        let partial = self.calls.iter_mut().find(|call| call.id == call_id)?;
        partial.asking = note.map(str::to_owned);
        let partial = self.calls.iter().find(|call| call.id == call_id)?;
        Some(self.row(partial))
    }

    /// Settles a step Sovra declined or refused, whatever the engine says later.
    pub fn refuse(
        &mut self,
        call_id: &str,
        state: CallState,
        note: Option<String>,
    ) -> Option<CodeCall> {
        let partial = self.calls.iter_mut().find(|call| call.id == call_id)?;
        partial.asking = None;
        partial.refused = Some((state, note));
        let partial = self.calls.iter().find(|call| call.id == call_id)?;
        Some(self.row(partial))
    }

    /// The request ended: every step still open is settled as `state` (stopped steps
    /// fail, since nothing more will come), and forgotten along with finished ones.
    pub fn finish(&mut self, state: CallState) -> Vec<CodeCall> {
        let open: Vec<CodeCall> = self
            .calls
            .iter()
            .map(|partial| self.row(partial))
            .filter(|call| !call.state.settled())
            .map(|mut call| {
                call.state = state;
                call.note = None;
                call.request = None;
                call
            })
            .collect();
        self.calls.clear();
        open
    }

    fn merge(&mut self, update: &Value) -> Option<CodeCall> {
        let id = text(update, "toolCallId")?;
        let index = match self.calls.iter().position(|call| call.id == id) {
            Some(index) => index,
            None if self.calls.len() >= MAX_OPEN_CALLS => return None,
            None => {
                self.calls.push(Partial {
                    id: id.to_owned(),
                    ..Partial::default()
                });
                self.calls.len() - 1
            }
        };
        let root = self.root.clone();
        let partial = &mut self.calls[index];
        if let Some(kind) = text(update, "kind") {
            kind.clone_into(&mut partial.kind);
        }
        if let Some(title) = text(update, "title").filter(|title| !title.trim().is_empty()) {
            title.clone_into(&mut partial.title);
        }
        if let Some(status) = text(update, "status") {
            status.clone_into(&mut partial.status);
        }
        let raw = update.get("rawInput");
        if let Some(Value::Object(input)) = raw
            && !input.is_empty()
        {
            partial.input = raw.cloned();
        }
        if let Some(command) = raw
            .and_then(|raw| text(raw, "command").or_else(|| text(raw, "cmd")))
            .filter(|command| !command.trim().is_empty())
        {
            partial.command = Some(command.to_owned());
        }
        // The step is the search itself only when its name is the tool's name; a
        // step that merely mentions the tool (looking it up, say) is not.
        if [text(update, "title"), text(update, "name")]
            .into_iter()
            .flatten()
            .any(names_knowledge_tool)
        {
            partial.knowledge = true;
        }
        if let Some(query) = raw
            .and_then(|raw| {
                text(raw, "query")
                    .or_else(|| raw.get("arguments").and_then(|inner| text(inner, "query")))
                    .or_else(|| raw.get("input").and_then(|inner| text(inner, "query")))
            })
            .filter(|query| !query.trim().is_empty())
        {
            partial.query = Some(query.to_owned());
        }
        if let Some(talk) = [text(update, "title"), text(update, "name")]
            .into_iter()
            .flatten()
            .find_map(|name| talk_request(name, raw))
        {
            partial.talk = Some(talk);
        } else if let Some(CodeToolRequest::MessageAgent { message, .. }) = &mut partial.talk
            && let Some(words) = raw.and_then(talk_message)
        {
            *message = words;
        }
        // An engine that names the file only in what it was asked to write.
        if partial.paths.is_empty()
            && let Some(path) = raw.and_then(|raw| {
                text(raw, "path")
                    .or_else(|| text(raw, "file_path"))
                    .or_else(|| text(raw, "filePath"))
            })
        {
            partial.paths = vec![path.to_owned()];
        }
        // An engine that reaches tool servers through a code step (`OpenCode`) names
        // the search inside that code.
        if let Some(query) = raw
            .and_then(|raw| text(raw, "code"))
            .and_then(knowledge_code)
        {
            partial.knowledge = true;
            partial.query = Some(query);
        }
        let locations: Vec<String> = list(update, "locations")
            .iter()
            .filter_map(|location| text(location, "path"))
            .map(str::to_owned)
            .collect();
        if !locations.is_empty() {
            partial.paths = locations;
        }
        let content = list(update, "content");
        let diffs: Vec<(&str, &Value)> = content
            .iter()
            .filter(|part| text(part, "type") == Some("diff"))
            .filter_map(|diff| Some((text(diff, "path")?, diff)))
            .collect();
        if !diffs.is_empty() {
            partial.changes = diffs
                .iter()
                .map(|(path, diff)| {
                    let before = text(diff, "oldText").filter(|old| !old.is_empty());
                    let after = text(diff, "newText").unwrap_or_default();
                    FileChange::between(&shown_path(&root, path), before, after)
                })
                .collect();
            if partial.paths.is_empty() {
                partial.paths = diffs.iter().map(|(path, _)| (*path).to_owned()).collect();
            }
        }
        let said: Vec<&str> = content
            .iter()
            .filter(|part| text(part, "type") == Some("content"))
            .filter_map(|part| part.get("content").and_then(|inner| text(inner, "text")))
            .collect();
        // A finished or running step's text is its output; before that an engine
        // uses the same field to describe what it is about to do.
        if !said.is_empty()
            && matches!(
                partial.status.as_str(),
                "in_progress" | "completed" | "failed"
            )
        {
            partial.output = output_tail(&unfenced(&said.join("\n")));
        }
        Some(self.row(&self.calls[index]))
    }

    fn row(&self, partial: &Partial) -> CodeCall {
        let kind = match partial.kind.as_str() {
            _ if partial.knowledge || partial.talk.is_some() => CallKind::Look,
            "edit" | "delete" | "move" => CallKind::Change,
            "execute" => CallKind::Command,
            "read" | "search" | "fetch" | "think" => CallKind::Look,
            _ if !partial.changes.is_empty() => CallKind::Change,
            _ if partial.command.is_some() => CallKind::Command,
            _ => CallKind::Service,
        };
        let (state, note) = match (&partial.refused, &partial.asking) {
            (Some((state, note)), _) => (*state, note.clone()),
            (None, Some(note)) => (
                CallState::Asking,
                Some(note.clone()).filter(|n| !n.is_empty()),
            ),
            (None, None) => (
                match partial.status.as_str() {
                    "completed" => CallState::Done,
                    "failed" => CallState::Failed,
                    _ => CallState::Running,
                },
                None,
            ),
        };
        let summary = if partial.knowledge {
            // The same words Sovra's own helper uses for the same search.
            match &partial.query {
                Some(query) => format!("Search memory for {}", one_line(query)),
                None => "Search memory".to_owned(),
            }
        } else if let Some(talk) = &partial.talk {
            one_line(&talk.summary())
        } else if let (Some(command), CallKind::Command) = (&partial.command, kind) {
            format!("Run {}", one_line(command))
        } else {
            let title = one_line(&partial.title.replace('`', ""));
            let title = self.relative_words(&title);
            if title.is_empty() {
                match kind {
                    CallKind::Change => "Change a file",
                    CallKind::Command => "Run a command",
                    CallKind::Look => "Look something up",
                    CallKind::Subagent => "Ask a subagent",
                    CallKind::Todos | CallKind::Service => "Use a tool",
                }
                .to_owned()
            } else {
                title
            }
        };
        let mut call = CodeCall {
            request: None,
            call_id: partial.id.clone(),
            kind,
            summary: clamp(&summary, MAX_SUMMARY_CHARS),
            state,
            note,
            output: match kind {
                CallKind::Command | CallKind::Look | CallKind::Subagent | CallKind::Service => {
                    partial.output.clone()
                }
                CallKind::Change | CallKind::Todos => String::new(),
            },
            change: partial.changes.first().cloned(),
            more_changes: partial.changes.iter().skip(1).cloned().collect(),
        };
        if call.state == CallState::Asking {
            call.ask_about(&self.request(partial));
        }
        call
    }

    /// Everything the engine asks to do, with its line breaks: what a person reads
    /// before allowing it. The row's own line is cut short.
    fn request(&self, partial: &Partial) -> String {
        if let Some(query) = partial.query.as_deref().filter(|_| partial.knowledge) {
            return format!("Search memory for {query}");
        }
        if let Some(talk) = &partial.talk {
            return talk.request();
        }
        // Only what the engine itself calls a command. Any other step that is given a
        // "command" is told by its name and all it is given: the rest may say where
        // the command runs, or that it is no command at all.
        if let Some(command) = partial
            .command
            .as_deref()
            .filter(|_| partial.kind == "execute")
        {
            return super::tools::with_facts(
                &self.command_facts(partial.input.as_ref(), command),
                &format!("Run {command}"),
            );
        }
        let title = self.relative_words(partial.title.trim());
        // Without a change to show, what the step was given is all there is to judge
        // it by: "create_issue" alone says nothing about the issue.
        match &partial.input {
            Some(input) if partial.changes.is_empty() => {
                let title = if title.is_empty() {
                    "Use a tool"
                } else {
                    title.as_str()
                };
                super::tools::with_input(title, input)
            }
            _ if partial.changes.is_empty() => title,
            _ => title.replace('`', ""),
        }
    }

    /// What else a command is given that decides what it does: the folder it runs in,
    /// its environment, its shell. The engine's own description of it is left out.
    fn command_facts(&self, input: Option<&Value>, command: &str) -> Vec<String> {
        let Some(fields) = input.and_then(Value::as_object) else {
            return Vec::new();
        };
        let mut facts = Vec::new();
        for (name, value) in fields {
            match (name.as_str(), value) {
                // An engine's own bookkeeping, never what the command does: which of its
                // tools runs it, how long it waits. Said only when it changes something
                // a person would care about, in words.
                ("variant" | "shell" | "tool", Value::String(shell))
                    if matches!(
                        shell.to_ascii_lowercase().as_str(),
                        "bash" | "sh" | "shell" | "zsh" | "exec" | "execute"
                    ) => {}
                (_, Value::Null)
                | (
                    "description" | "timeout" | "timeout_ms" | "timeoutMs" | "timeout_secs"
                    | "yield_time_ms",
                    _,
                )
                | ("is_background" | "run_in_background" | "background", Value::Bool(false)) => {}
                ("is_background" | "run_in_background" | "background", Value::Bool(true)) => {
                    facts.push("It keeps running in the background.".to_owned());
                }
                ("command" | "cmd", Value::String(given)) if given == command => {}
                ("cwd" | "workdir", Value::String(folder)) => {
                    let here = folder.trim().is_empty()
                        || folder.trim_end_matches('/') == self.root.trim_end_matches('/');
                    if !here {
                        facts.push(super::tools::in_folder(folder));
                    }
                }
                _ => facts.push(super::tools::field(name, value)),
            }
        }
        facts
    }

    /// Project paths inside a title are shown relative, as everywhere on the page.
    fn relative_words(&self, title: &str) -> String {
        let root = self.root.trim_end_matches('/');
        if root.is_empty() {
            return title.to_owned();
        }
        title
            .replace(&format!("{root}/"), "")
            .replace(root, "the project folder")
    }

    fn actions(&self, partial: &Partial) -> Vec<ToolAction> {
        let paths = || partial.paths.iter().map(|path| resolve(&self.root, path));
        if partial.knowledge {
            // Reading what Sovra remembers is checked as the built-in helper's
            // own search is.
            return vec![ToolAction::Tool {
                action: "knowledge".to_owned(),
                resource: partial.query.clone().unwrap_or_default(),
                read_only: true,
            }];
        }
        if partial.talk.is_some() {
            return vec![super::tools::talk_action()];
        }
        match partial.kind.as_str() {
            "edit" | "delete" | "move" => {
                let edits: Vec<_> = paths().map(ToolAction::Edit).collect();
                if edits.is_empty() {
                    vec![changing("edit", &partial.title)]
                } else {
                    edits
                }
            }
            "execute" => match &partial.command {
                Some(command) => CodeToolRequest::Command {
                    command: command.clone(),
                    description: String::new(),
                    timeout_secs: 0,
                    background: false,
                    workdir: String::new(),
                }
                .action(&self.root)
                .into_iter()
                .collect(),
                None => vec![changing("bash", &partial.title)],
            },
            "read" | "search" => {
                let reads: Vec<_> = paths().map(ToolAction::Read).collect();
                if reads.is_empty() {
                    vec![ToolAction::Read(ProjectPath::Inside(String::new()))]
                } else {
                    reads
                }
            }
            "fetch" | "think" => vec![ToolAction::Tool {
                action: partial.kind.clone(),
                resource: partial.title.clone(),
                read_only: true,
            }],
            // A tool Sovra cannot see into counts as changing, as an unannotated
            // connected service's tool does.
            _ => vec![changing("engine", &partial.title)],
        }
    }
}

/// The query of a code step that does nothing but call Sovra's knowledge search:
/// `return await tools.sovra.search_knowledge({ query: 'favourite editor' });`.
/// Anything more than that one call (a second statement, another tool) is not
/// recognised, so it is judged as the unknown code it is.
fn knowledge_code(code: &str) -> Option<String> {
    let code = code.trim().trim_end_matches(';').trim_end();
    let code = code.strip_prefix("return ").unwrap_or(code).trim_start();
    let code = code.strip_prefix("await ").unwrap_or(code).trim_start();
    let call = code
        .strip_prefix("tools.sovra.")?
        .strip_prefix(KNOWLEDGE_TOOL)?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let arguments = call.trim().strip_prefix('{')?.strip_suffix('}')?.trim();
    let value = arguments
        .strip_prefix("query")
        .or_else(|| arguments.strip_prefix("\"query\""))?
        .trim_start()
        .strip_prefix(':')?
        .trim();
    let quote = value
        .chars()
        .next()
        .filter(|quote| matches!(quote, '\'' | '"' | '`'))?;
    let rest = &value[quote.len_utf8()..];
    let end = rest.find(quote)?;
    // Only an optional limit may follow the query; nothing that could run.
    let after = rest[end + quote.len_utf8()..]
        .trim()
        .trim_start_matches(',')
        .trim();
    let limit_only = after.is_empty()
        || after.strip_prefix("limit").is_some_and(|limit| {
            limit
                .trim_start()
                .strip_prefix(':')
                .is_some_and(|number| number.trim().chars().all(|c| c.is_ascii_digit()))
        });
    let query = &rest[..end];
    (limit_only && !query.contains(['\\', '$'])).then(|| query.to_owned())
}

/// Whether a step's name is Sovra's knowledge search as an engine names a tool
/// from a server: one word ending in the tool's name (`mcp__sovra__search_knowledge`).
fn names_knowledge_tool(name: &str) -> bool {
    let name = name.trim().trim_matches('`');
    !name.contains(char::is_whitespace) && name.ends_with(KNOWLEDGE_TOOL)
}

/// One of Sovra's tools for talking to other agents, by the name an engine gives a
/// tool from a server (`mcp__sovra__list_agents`, or Codex's `sovra: list_agents`). The server's own name must be
/// there too: another server may well have a `list_agents`.
fn talk_request(name: &str, raw: Option<&Value>) -> Option<CodeToolRequest> {
    let name = name.trim().trim_matches('`');
    let name = name
        .strip_prefix("sovra: ")
        .map_or_else(|| name.to_owned(), |tool| format!("sovra:{tool}"));
    if name.contains(char::is_whitespace) {
        return None;
    }
    let server = name
        .strip_suffix(super::agent_talk::LIST_TOOL)
        .map(|server| (server, true))
        .or_else(|| {
            name.strip_suffix(super::agent_talk::MESSAGE_TOOL)
                .map(|server| (server, false))
        });
    let (server, list) = server?;
    let server = server.trim_end_matches(['_', '.', '/', ':', '-']);
    if !matches!(server, "sovra" | "mcp__sovra" | "mcp_sovra" | "mcp.sovra") {
        return None;
    }
    Some(if list {
        CodeToolRequest::ListAgents
    } else {
        CodeToolRequest::MessageAgent {
            agent: String::new(),
            message: raw.and_then(talk_message).unwrap_or_default(),
        }
    })
}

fn talk_message(raw: &Value) -> Option<String> {
    text(raw, "message")
        .or_else(|| {
            raw.get("arguments")
                .or_else(|| raw.get("input"))
                .and_then(|inner| text(inner, "message"))
        })
        .map(str::to_owned)
}

fn changing(action: &str, resource: &str) -> ToolAction {
    ToolAction::Tool {
        action: action.to_owned(),
        resource: resource.to_owned(),
        read_only: false,
    }
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn chunk(update: &Value) -> Option<String> {
    update
        .get("content")
        .and_then(|content| text(content, "text"))
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn plan(update: &Value) -> Vec<TodoItem> {
    let mut active = false;
    list(update, "entries")
        .iter()
        .filter_map(|entry| {
            let content = clamp(text(entry, "content")?.trim(), 400);
            if content.is_empty() {
                return None;
            }
            let status = match text(entry, "status").unwrap_or("pending") {
                "completed" => TodoStatus::Completed,
                // Sovra shows one item as happening now; an engine may mark several.
                "in_progress" if !active => {
                    active = true;
                    TodoStatus::InProgress
                }
                _ => TodoStatus::Pending,
            };
            Some(TodoItem { content, status })
        })
        .take(MAX_TODOS)
        .collect()
}

fn shown_path(root: &str, path: &str) -> String {
    match resolve(root, path) {
        ProjectPath::Inside(relative) if !relative.is_empty() => relative,
        ProjectPath::Inside(_) | ProjectPath::Outside(_) => path.to_owned(),
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clamp(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut clamped: String = text.chars().take(max.saturating_sub(1)).collect();
    clamped.push('…');
    clamped
}

/// Output an engine wrapped in a Markdown code fence, without the fence.
fn unfenced(text: &str) -> String {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return text.to_owned();
    };
    let Some(body) = rest.strip_suffix("```") else {
        return text.to_owned();
    };
    // Drop the language word on the opening line.
    body.split_once('\n').map_or(String::new(), |(_, body)| {
        body.trim_end_matches('\n').to_owned()
    })
}

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;
