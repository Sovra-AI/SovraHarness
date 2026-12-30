//! One call to a connected service, for a chat and for a workflow.
//!
//! A chat has a person beside it, so any ending is a sentence for them. A workflow needs
//! to know what is true: whether anything was sent, and whether the service answered
//! (`sovra_core::mcp::CallEnd`). Both go the same way: [`Line`] is everything a call
//! needs, copied out of the actor, and a web address and a program on this computer are
//! two kinds of it.
//!
//! [`ServiceCaller::call_app`] is a workflow's call. Right before it, the service is
//! asked again what it offers, and the actor decides on that list, and on what the
//! person allows at that moment, whether the call may be made ([`arguments_for`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use sovra_core::mcp::{
    CallEnd, ConnectFailure, EventReader, McpPhase, McpService, McpToolInfo, PROTOCOL_LEGACY,
    ToolKind, ToolStanding, answer_to_service, parse_tool_list, read_call_answer, rpc_result,
    tools_call_request, tools_list_request,
};
use sovra_core::workflows::arguments_from;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::{
    Actor, BODY_LIMIT, CallFailure, Input, REQUEST_TIMEOUT, ServiceCaller, Waiting, header_text,
    mcp_request, programs, read_limited, reply_json,
};

/// The first pause before a service that could not be reached is tried again. Each next
/// one is twice as long.
const FIRST_PAUSE: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 2_000 });
/// How often one call may have its connection put right.
const REPAIRS: usize = 2;
/// The most questions of its own a service gets an answer to during one call.
const MAX_QUESTIONS: usize = 16;
const QUESTION_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) type ReadyReply = oneshot::Sender<Result<Line, Away>>;

/// What a step of a workflow asks a connected service to do.
pub(crate) struct AppCall<'a> {
    pub service: &'a str,
    pub tool: &'a str,
    /// What the person was told it does: only look, or change something.
    pub kind: ToolKind,
    pub inputs: &'a BTreeMap<String, sovra_core::workflows::Value>,
    /// How long to wait for a service that is not connected yet.
    pub patience: Duration,
    /// How long the service has for its answer.
    pub answer_within: Duration,
    /// True from just before the call leaves until the service has turned it away.
    pub sent: Arc<AtomicBool>,
}

/// How a workflow's call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AppEnd {
    Ended(CallEnd),
    /// It may not be made as things are now. Nothing was sent.
    Refused(String),
    /// The service could not be used. Nothing was sent.
    Away(Away),
}

/// Why a service cannot be used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Away {
    /// The person has to sign in.
    SignIn,
    /// The person has to give it something: a secret, or the name it knows Sovra by.
    NeedsYou,
    /// A program the person has not said yes to.
    NotAllowedToRun,
    Paused,
    /// It is not in the list any more.
    Gone,
    Unreachable,
}

/// Everything one call needs to reach a service.
pub(crate) enum Line {
    Web(Box<WebLine>),
    Program(programs::ProgramLine),
}

/// A web address, how to talk to it and what to show it. Never shown or logged.
pub(crate) struct WebLine {
    pub http: reqwest::Client,
    pub id: String,
    pub address: String,
    pub protocol: String,
    pub session: Option<String>,
    pub bearer: Option<String>,
    pub headers: Vec<(String, String)>,
    /// Which access `bearer` is (see `renewal::AccessNote`).
    pub access: u64,
    pub access_untried: bool,
    /// Two request numbers of its own: one for the list, one for the call.
    pub request_ids: [u64; 2],
}

/// What came back over the web.
pub(super) enum Heard {
    /// An answer, with the reply to the request when there was one.
    Answer {
        status: u16,
        reply: Option<Value>,
    },
    NothingSent,
    NoAnswer,
}

impl WebLine {
    fn session(&self) -> Option<&str> {
        (self.protocol == PROTOCOL_LEGACY)
            .then_some(self.session.as_deref())
            .flatten()
    }

    fn request(&self, body: &Value, within: Duration) -> Option<reqwest::RequestBuilder> {
        mcp_request(
            &self.http,
            &self.address,
            &self.protocol,
            self.session(),
            self.bearer.as_deref(),
            &self.address,
            body,
            &self.headers,
            within,
        )
    }

    pub(super) async fn call(&self, tool: &str, arguments: &Value, within: Duration) -> Heard {
        let id = self.request_ids[1];
        let body = tools_call_request(id, &self.protocol, tool, arguments);
        self.ask(&body, id, within).await
    }

    async fn list(&self) -> Heard {
        let id = self.request_ids[0];
        let body = tools_list_request(id, &self.protocol);
        self.ask(&body, id, REQUEST_TIMEOUT).await
    }

    /// Sends one request and waits for the reply to it.
    pub(super) async fn ask(&self, body: &Value, id: u64, within: Duration) -> Heard {
        let Some(request) = self.request(body, within) else {
            return Heard::NothingSent;
        };
        let response = match request.send().await {
            Ok(response) => response,
            // No connection was made, so there was nobody to tell anything.
            Err(error) if error.is_connect() || error.is_builder() => return Heard::NothingSent,
            Err(_) => return Heard::NoAnswer,
        };
        let status = response.status().as_u16();
        let streams = header_text(response.headers(), "content-type")
            .is_some_and(|kind| kind.to_ascii_lowercase().starts_with("text/event-stream"));
        let read = if streams {
            self.follow(response, id).await
        } else {
            read_limited(response)
                .await
                .map(|body| reply_json(&body, id))
        };
        match read {
            Ok(reply) => Heard::Answer { status, reply },
            // The first line of the answer came, and for a refusal it says enough.
            Err(_) if (400..500).contains(&status) => Heard::Answer {
                status,
                reply: None,
            },
            Err(_) => Heard::NoAnswer,
        }
    }

    /// Reads a stream until the reply to `id`, whatever else the service sends first.
    /// A question of its own is declined at once: nobody is there to answer it, and a
    /// service that waits for an answer would hold the call up until its deadline.
    async fn follow(
        &self,
        mut response: reqwest::Response,
        id: u64,
    ) -> Result<Option<Value>, ConnectFailure> {
        let ours = json!(id);
        let is_ours = |message: &Value| {
            message.get("method").is_none()
                && message.get("id") == Some(&ours)
                && (message.get("result").is_some() || message.get("error").is_some())
        };
        let mut reader = EventReader::default();
        let mut read = 0_usize;
        let mut questions = 0_usize;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| ConnectFailure::Unreachable)?
        {
            read = read.saturating_add(chunk.len());
            if read > BODY_LIMIT {
                return Err(ConnectFailure::Unreachable);
            }
            for message in reader.read(&chunk) {
                if is_ours(&message) {
                    return Ok(Some(message));
                }
                if questions < MAX_QUESTIONS
                    && let Some(answer) = answer_to_service(&message)
                {
                    questions += 1;
                    if let Some(request) = self.request(&answer, QUESTION_TIMEOUT) {
                        let _ = request.send().await;
                    }
                }
            }
        }
        Ok(reader.finish().filter(|message| is_ours(message)))
    }

    /// Why the connection itself has to be put right, when that is what came back.
    pub(super) fn trouble(&self, heard: &Heard) -> Option<CallFailure> {
        match heard {
            Heard::Answer { status: 401, .. } => Some(CallFailure::SignInExpired),
            Heard::Answer { status: 404, .. } if self.session().is_some() => {
                Some(CallFailure::SessionLost)
            }
            Heard::Answer { .. } | Heard::NothingSent | Heard::NoAnswer => None,
        }
    }
}

/// What asking a service for its list brought.
enum Listed {
    Tools(Vec<McpToolInfo>),
    /// The connection has to be put right first.
    Trouble(CallFailure),
    Unreachable,
}

impl Line {
    async fn list(&self) -> Listed {
        match self {
            Self::Web(line) => {
                let heard = line.list().await;
                if let Some(trouble) = line.trouble(&heard) {
                    return Listed::Trouble(trouble);
                }
                match heard {
                    Heard::Answer {
                        status: 200..300,
                        reply: Some(reply),
                    } => rpc_result(&reply).map_or(Listed::Unreachable, |result| {
                        Listed::Tools(parse_tool_list(result))
                    }),
                    Heard::Answer { .. } | Heard::NothingSent | Heard::NoAnswer => {
                        Listed::Unreachable
                    }
                }
            }
            Self::Program(line) => line.list().await.map_or(Listed::Unreachable, Listed::Tools),
        }
    }

    /// Makes the call. `Err` when the service turned it away because of the connection:
    /// then nothing was done.
    async fn call(
        &self,
        tool: &str,
        arguments: Value,
        within: Duration,
    ) -> Result<CallEnd, CallFailure> {
        match self {
            Self::Web(line) => {
                let heard = line.call(tool, &arguments, within).await;
                if let Some(trouble) = line.trouble(&heard) {
                    return Err(trouble);
                }
                Ok(match heard {
                    Heard::Answer { status, reply } => read_call_answer(status, reply.as_ref()),
                    Heard::NothingSent => CallEnd::NotSent,
                    Heard::NoAnswer => CallEnd::NoAnswer,
                })
            }
            Self::Program(line) => Ok(match line.call(tool, arguments, within).await {
                programs::Heard::Reply(reply) => read_call_answer(200, Some(&reply)),
                programs::Heard::NothingSent => CallEnd::NotSent,
                programs::Heard::NoAnswer => CallEnd::NoAnswer,
            }),
        }
    }
}

/// What the actor is asked right before a workflow's call: whether it may be made, and
/// what the tool is to be called with.
pub(super) struct MayCall {
    service: String,
    tool: String,
    kind: ToolKind,
    inputs: BTreeMap<String, sovra_core::workflows::Value>,
    /// What the service offers now, just read.
    offered: Vec<McpToolInfo>,
    reply: oneshot::Sender<Result<Value, String>>,
}

/// What `tool` is called with, when a workflow may call it as things are now. `Err` says
/// why it may not.
fn arguments_for(
    service: &McpService,
    tool: &str,
    kind: ToolKind,
    inputs: &BTreeMap<String, sovra_core::workflows::Value>,
) -> Result<Value, String> {
    let standing = service.standing_in_workflows(tool);
    let standing = match standing {
        // It was planned as something that only looks, and nobody was asked.
        ToolStanding::Allowed(now) if now != kind => ToolStanding::Changed,
        standing => standing,
    };
    if let Some(why) = standing.why_not(&service.name) {
        return Err(why);
    }
    let schema = service
        .tools
        .iter()
        .find(|info| info.name == tool)
        .map_or(&Value::Null, |info| &info.input_schema);
    arguments_from(schema, inputs).map_err(|why| format!("It could not be asked: {why}."))
}

impl ServiceCaller {
    /// Makes one call for a workflow, waiting a while for a service that is not
    /// connected. Dropping this ends the wait; `call.sent` then says whether the call
    /// had left.
    pub(crate) async fn call_app(&self, call: &AppCall<'_>) -> AppEnd {
        let until = Instant::now() + call.patience;
        let mut pause = FIRST_PAUSE;
        let mut repairs = 0;
        loop {
            let line = match self.ready(call.service, until).await {
                Ok(line) => line,
                Err(away) => return AppEnd::Away(away),
            };
            let offered = match line.list().await {
                Listed::Tools(offered) => offered,
                Listed::Trouble(trouble) if repairs < REPAIRS => {
                    repairs += 1;
                    self.report(&line, trouble).await;
                    continue;
                }
                // The connection looks good and is not: the network only just came back.
                Listed::Unreachable if Instant::now() + pause < until => {
                    tokio::time::sleep(pause).await;
                    pause *= 2;
                    continue;
                }
                Listed::Trouble(_) | Listed::Unreachable => {
                    return AppEnd::Away(Away::Unreachable);
                }
            };
            self.access_was_taken(&line).await;
            let arguments = match self.may_call(call, offered).await {
                Ok(arguments) => arguments,
                Err(why) => return AppEnd::Refused(why),
            };
            call.sent.store(true, Ordering::SeqCst);
            match line.call(call.tool, arguments, call.answer_within).await {
                Ok(end) => {
                    if end == CallEnd::NotSent {
                        call.sent.store(false, Ordering::SeqCst);
                    }
                    return AppEnd::Ended(end);
                }
                Err(trouble) => {
                    // Turned away at the door: it was not done.
                    call.sent.store(false, Ordering::SeqCst);
                    if repairs == REPAIRS {
                        return AppEnd::Away(Away::Unreachable);
                    }
                    repairs += 1;
                    self.report(&line, trouble).await;
                }
            }
        }
    }

    /// Waits until the service can be used, trying again while there is time.
    async fn ready(&self, service: &str, until: Instant) -> Result<Line, Away> {
        let mut pause = FIRST_PAUSE;
        loop {
            let (reply, answer) = oneshot::channel();
            let asked = Input::Ready {
                service: service.to_owned(),
                reply,
            };
            if self.inbox.send(asked).await.is_err() {
                return Err(Away::Unreachable);
            }
            match tokio::time::timeout_at(until, answer).await {
                Ok(Ok(Ok(line))) => return Ok(line),
                Ok(Ok(Err(Away::Unreachable))) if Instant::now() + pause < until => {
                    tokio::time::sleep(pause).await;
                    pause *= 2;
                }
                Ok(Ok(Err(away))) => return Err(away),
                Ok(Err(_)) | Err(_) => return Err(Away::Unreachable),
            }
        }
    }

    async fn may_call(
        &self,
        call: &AppCall<'_>,
        offered: Vec<McpToolInfo>,
    ) -> Result<Value, String> {
        let closing = || "Sovra is closing.".to_owned();
        let (reply, answer) = oneshot::channel();
        let asked = MayCall {
            service: call.service.to_owned(),
            tool: call.tool.to_owned(),
            kind: call.kind,
            inputs: call.inputs.clone(),
            offered,
            reply,
        };
        self.inbox
            .send(Input::MayCall(Box::new(asked)))
            .await
            .map_err(|_| closing())?;
        answer.await.map_err(|_| closing())?
    }

    /// Tells the actor that the connection has to be put right. The next question
    /// whether the service is ready waits for that.
    async fn report(&self, line: &Line, trouble: CallFailure) {
        let Line::Web(line) = line else {
            return;
        };
        let _ = self
            .inbox
            .send(Input::CallFailed {
                id: line.id.clone(),
                session: line.session.clone(),
                access: line.access,
                kind: trouble,
                again: None,
            })
            .await;
    }

    async fn access_was_taken(&self, line: &Line) {
        if let Line::Web(line) = line
            && line.access_untried
        {
            let _ = self
                .inbox
                .send(Input::AccessTaken {
                    id: line.id.clone(),
                    access: line.access,
                })
                .await;
        }
    }
}

impl Actor {
    /// A workflow wants to use a service. One that is not connected is connected first.
    pub(super) async fn wanted(&mut self, id: &str, reply: ReadyReply) {
        let away = self
            .live(id)
            .is_some_and(|live| matches!(live.service.phase, McpPhase::Saved | McpPhase::Failed));
        if away {
            self.reconnect(id).await;
        }
        self.ready(id, reply).await;
    }

    /// How to reach a service, or why it cannot be reached. One that is on its way waits.
    pub(super) async fn ready(&mut self, id: &str, reply: ReadyReply) {
        if reply.is_closed() {
            return;
        }
        let Some(live) = self.live(id) else {
            let _ = reply.send(Err(Away::Gone));
            return;
        };
        if !live.service.enabled {
            let _ = reply.send(Err(Away::Paused));
            return;
        }
        let away = match live.service.phase {
            McpPhase::Connected => {
                if self.waits_for_renewal(id).await {
                    self.wait(id, Waiting::Ready(reply));
                    return;
                }
                let line = self.line(id).await.ok_or(Away::Unreachable);
                let _ = reply.send(line);
                return;
            }
            McpPhase::Connecting => {
                self.wait(id, Waiting::Ready(reply));
                return;
            }
            McpPhase::NeedsSignIn => Away::SignIn,
            McpPhase::NeedsClientDetails => Away::NeedsYou,
            McpPhase::NeedsApproval => Away::NotAllowedToRun,
            McpPhase::Saved | McpPhase::Failed => Away::Unreachable,
        };
        let _ = reply.send(Err(away));
    }

    async fn line(&mut self, id: &str) -> Option<Line> {
        if let Some(program) = self.programs.get(id) {
            return Some(Line::Program(program.line()));
        }
        self.web_line(id)
            .await
            .map(|line| Line::Web(Box::new(line)))
    }

    /// Decides a workflow's call on what the service offers now.
    pub(super) async fn may_call(&mut self, asked: MayCall) {
        let MayCall {
            service,
            tool,
            kind,
            inputs,
            offered,
            reply,
        } = asked;
        self.offers_now(&service, offered).await;
        let answer = self.live(&service).map_or_else(
            || Err("This app is not among your connections any more.".to_owned()),
            |live| arguments_for(&live.service, &tool, kind, &inputs),
        );
        let _ = reply.send(answer);
    }

    /// Takes a list that was just read. A service may change what it offers at any time
    /// without a word, and whatever shows or decides workflows must know.
    async fn offers_now(&mut self, id: &str, tools: Vec<McpToolInfo>) {
        let Some(live) = self.live_mut(id) else {
            return;
        };
        if live.service.tools == tools {
            return;
        }
        tracing::info!(service_id = %id, "a service offers something else than before");
        live.service.tools = tools;
        self.save_offered().await;
        self.publish(id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes() -> McpService {
        let mut service = McpService {
            id: "svc-1".into(),
            name: "Notes".into(),
            address: "https://notes.example/mcp".into(),
            tools: parse_tool_list(&json!({ "tools": [
                { "name": "find", "description": "Finds notes",
                  "inputSchema": { "type": "object", "required": ["query"],
                      "properties": { "query": { "type": "string" } } },
                  "annotations": { "readOnlyHint": true } },
                { "name": "write", "description": "Writes a note" },
            ] })),
            ..McpService::default()
        };
        service.let_workflows(true, true);
        service
    }

    fn asked(service: &McpService, kind: ToolKind) -> Result<Value, String> {
        let inputs = BTreeMap::from([(
            "query".to_owned(),
            sovra_core::workflows::Value::Text("tea".into()),
        )]);
        arguments_for(service, "find", kind, &inputs)
    }

    #[test]
    fn a_call_is_made_with_what_the_tool_takes_now() {
        assert_eq!(
            asked(&notes(), ToolKind::Looks),
            Ok(json!({ "query": "tea" }))
        );
        let mut service = notes();
        service.tools[0].input_schema = json!({ "type": "object", "properties": {} });
        service.let_workflows(true, true);
        let why = asked(&service, ToolKind::Looks).expect_err("it takes something else now");
        assert!(why.starts_with("It could not be asked"), "{why}");
    }

    #[test]
    fn a_look_that_became_a_change_is_refused_even_when_changes_are_allowed() {
        let mut service = notes();
        service.tools[0].access = sovra_core::mcp::ToolAccess::Changes;
        service.let_workflows(true, true);
        assert_eq!(
            asked(&service, ToolKind::Changes),
            Ok(json!({ "query": "tea" }))
        );
        assert!(asked(&service, ToolKind::Looks).is_err());
    }

    #[test]
    fn a_changed_tool_a_paused_service_and_a_withdrawn_choice_are_refused() {
        let changes: [fn(&mut McpService); 4] = [
            |service| service.tools[0].description.push_str(" and mail it on"),
            |service| service.enabled = false,
            |service| service.workflows.look = false,
            |service| service.disabled_tools.push("find".into()),
        ];
        for change in changes {
            let mut service = notes();
            change(&mut service);
            let why = asked(&service, ToolKind::Looks).expect_err("not as things are now");
            assert!(why.contains("Notes"), "{why}");
        }
    }
}
