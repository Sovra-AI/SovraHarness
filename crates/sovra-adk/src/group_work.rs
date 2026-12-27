//! Work handoff through the group (`sovra_core::group::work`), on both sides.
//!
//! - [`GroupLlm`] is the model a computer with no AI of its own uses: it turns the
//!   conversation into a text-only chat job and hands it to a free computer in the
//!   group. Tool declarations never travel; a helper that answers with text is all
//!   a handed-off turn can do.
//! - [`HarnessWork`] answers such a job on this computer's own AI, with no tools, so
//!   another person's request can never reach this computer's tools or files.

use std::sync::Arc;

use adk_core::{Content, FinishReason, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part};
use futures::StreamExt as _;
use std::sync::atomic::{AtomicBool, Ordering};

use sovra_core::group::{
    ChatJob, DeviceId, JobTurn, WorkError, WorkModel, WorkPeer, WorkTicket, check_job,
};

/// Longest answer a helping computer sends back, in bytes.
const MAX_ANSWER_BYTES: usize = 256 * 1024;
/// Maximum total time spent waiting for one handed-off helper turn.
const MAX_TURN_DURATION: std::time::Duration = std::time::Duration::from_secs(180);
/// Maximum consecutive empty progress polls before treating the helper as stalled.
const MAX_EMPTY_POLLS: u32 = 120;

/// Fixed non-leaking system instruction sent with borrowed group chat jobs.
const GROUP_HELPER_SYSTEM_INSTRUCTION: &str = "You are a helpful assistant answering a conversation through a Sovra group helper. Reply with plain text only. You have no tools, files, accounts, web search, or access to either computer's private data.";

fn text_of(content: &Content) -> String {
    content
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Finds the byte range of an ASCII case-insensitive tag `<name ...>` starting at or after `from`.
fn find_open_tag(text: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let tag = name.as_bytes();
    let mut i = from;
    while i + 1 + tag.len() < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1..i + 1 + tag.len()].eq_ignore_ascii_case(tag)
            && matches!(
                bytes[i + 1 + tag.len()],
                b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'
            )
            && let Some(rel_gt) = text[i..].find('>')
        {
            return Some((i, i + rel_gt + 1));
        }
        i += 1;
    }
    None
}

/// Finds the byte range of an ASCII case-insensitive closing tag `</name>` starting at or after `from`.
fn find_close_tag(text: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let tag = name.as_bytes();
    let mut i = from;
    while i + 2 + tag.len() < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2..i + 2 + tag.len()].eq_ignore_ascii_case(tag)
            && matches!(
                bytes[i + 2 + tag.len()],
                b'>' | b' ' | b'\t' | b'\r' | b'\n'
            )
            && let Some(rel_gt) = text[i..].find('>')
        {
            return Some((i, i + rel_gt + 1));
        }
        i += 1;
    }
    None
}

/// Drops inline XML-style tool-call blocks so tool syntax never travels to a peer.
/// Handles case-insensitivity and tag attributes, and drops only the stray opening
/// tag if unclosed so the rest of the person's message is not lost.
fn strip_tool_blocks(text: &str) -> String {
    let mut out = text.to_owned();
    for tag in ["tool_call", "function_call"] {
        let mut cursor = 0;
        while let Some((start, open_end)) = find_open_tag(&out, tag, cursor) {
            if let Some((_, close_end)) = find_close_tag(&out, tag, open_end) {
                out.replace_range(start..close_end, "");
                cursor = start;
            } else {
                // Unclosed tag: remove only the opening tag so trailing user text survives.
                out.replace_range(start..open_end, "");
                cursor = start;
            }
        }
    }
    out.trim().to_owned()
}

/// The words of a model request as a chat job: system instructions are replaced
/// with a minimal non-leaking prompt so owner profile details, personal memories,
/// other-group notes and tool prompts can never leave this computer. Only clean
/// text parts of the conversation turns are kept.
pub fn job_from_request(request: &LlmRequest) -> ChatJob {
    let mut turns = Vec::new();
    for content in &request.contents {
        if content.role == "system" {
            continue;
        }
        let text = strip_tool_blocks(&text_of(content));
        if text.is_empty() {
            continue;
        }
        match content.role.as_str() {
            "model" | "assistant" => turns.push(JobTurn {
                from_person: false,
                text,
            }),
            _ => turns.push(JobTurn {
                from_person: true,
                text,
            }),
        }
    }
    ChatJob {
        instructions: GROUP_HELPER_SYSTEM_INSTRUCTION.to_owned(),
        turns,
    }
    .trimmed()
}

fn unavailable(message: String) -> adk_core::AdkError {
    adk_core::AdkError::new(
        adk_core::ErrorComponent::Model,
        adk_core::ErrorCategory::Unavailable,
        "model.sovra.group_helper",
        message,
    )
}

/// A model that is another computer in the group.
pub struct GroupLlm {
    peer: Arc<dyn WorkPeer>,
}

impl std::fmt::Debug for GroupLlm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupLlm").finish_non_exhaustive()
    }
}

impl GroupLlm {
    pub fn new(peer: Arc<dyn WorkPeer>) -> Self {
        Self { peer }
    }
}

/// Following one handed-off answer: where it is, and whether to stop it if the
/// chat stops reading (the stream is dropped, e.g. the person pressed Stop).
struct Following {
    peer: Arc<dyn WorkPeer>,
    job: ChatJob,
    ticket: WorkTicket,
    offset: usize,
    avoided: Vec<DeviceId>,
    finished: bool,
    started: std::time::Instant,
    empty_polls: u32,
}

impl Drop for Following {
    fn drop(&mut self) {
        if !self.finished {
            self.peer.cancel(&self.ticket);
        }
    }
}

fn chunk(text: String, last: bool) -> LlmResponse {
    LlmResponse {
        content: (!text.is_empty()).then(|| Content::new("model").with_text(text)),
        partial: !last,
        turn_complete: last,
        finish_reason: last.then_some(FinishReason::Stop),
        ..LlmResponse::default()
    }
}

/// The next piece of the answer, moving to another free computer if the helper
/// disappears before it said anything (nothing is repeated: no tools ran).
async fn next_piece(
    mut following: Following,
) -> Option<(adk_core::Result<LlmResponse>, Following)> {
    if following.finished {
        return None;
    }
    loop {
        if following.started.elapsed() >= MAX_TURN_DURATION {
            following.finished = true;
            return Some((
                Err(unavailable(
                    "The helping computer took too long to answer. Try again or connect an AI in Models."
                        .into(),
                )),
                following,
            ));
        }
        match following
            .peer
            .next(&following.ticket, following.offset)
            .await
        {
            Ok(progress) => {
                following.offset += progress.text.len();
                if let Some(reason) = progress.failed {
                    following.finished = true;
                    return Some((
                        Err(unavailable(format!(
                            "The helping computer stopped: {reason}"
                        ))),
                        following,
                    ));
                }
                if progress.done {
                    following.finished = true;
                    return Some((Ok(chunk(progress.text, true)), following));
                }
                if !progress.text.is_empty() {
                    following.empty_polls = 0;
                    return Some((Ok(chunk(progress.text, false)), following));
                }
                following.empty_polls = following.empty_polls.saturating_add(1);
                if following.empty_polls >= MAX_EMPTY_POLLS {
                    following.finished = true;
                    return Some((
                        Err(unavailable(
                            "The helping computer stopped responding. Try again or connect an AI in Models."
                                .into(),
                        )),
                        following,
                    ));
                }
            }
            Err(error) if following.offset == 0 && following.avoided.len() < 3 => {
                following.avoided.push(following.ticket.helper);
                following.empty_polls = 0;
                if let Ok(ticket) = following
                    .peer
                    .start(following.job.clone(), &following.avoided)
                    .await
                {
                    following.ticket = ticket;
                } else {
                    following.finished = true;
                    return Some((
                        Err(unavailable(format!(
                            "{error}. Connect an AI in Models, or try again when another computer is on."
                        ))),
                        following,
                    ));
                }
            }
            Err(error) => {
                following.finished = true;
                return Some((
                    Err(unavailable(format!(
                        "The helping computer went away mid-answer: {error}"
                    ))),
                    following,
                ));
            }
        }
    }
}

#[async_trait::async_trait]
impl Llm for GroupLlm {
    fn name(&self) -> &'static str {
        "group-helper"
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        _stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let job = job_from_request(&request);
        let ticket = self.peer.start(job.clone(), &[]).await.map_err(|error| {
            unavailable(format!(
                "{error}. Connect an AI in Models, or try again when another computer is on."
            ))
        })?;
        let following = Following {
            peer: self.peer.clone(),
            job,
            ticket,
            offset: 0,
            avoided: Vec::new(),
            finished: false,
            started: std::time::Instant::now(),
            empty_polls: 0,
        };
        Ok(Box::pin(futures::stream::unfold(following, next_piece)))
    }
}

/// This computer's own AI answering a group member's chat job, without tools.
pub struct HarnessWork {
    llm: Arc<dyn Llm>,
}

impl std::fmt::Debug for HarnessWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HarnessWork").finish_non_exhaustive()
    }
}

impl HarnessWork {
    pub fn new(llm: Arc<dyn Llm>) -> Self {
        Self { llm }
    }
}

/// What another person's computer is told when this one's AI fails. The real
/// error can name the model, a private address, an account or part of a key, so
/// it stays in this computer's log and only one of three fixed reasons leaves.
fn shareable_failure(error: &adk_core::AdkError) -> WorkError {
    tracing::warn!(%error, "the AI failed while helping another computer");
    let reason = if error.code == crate::admission::ERROR_CODE {
        "the request was too long for its AI"
    } else if error.category == adk_core::ErrorCategory::Forbidden {
        "its AI refused the request"
    } else {
        "its AI is not available right now"
    };
    WorkError::Failed(reason.into())
}

#[async_trait::async_trait]
impl WorkModel for HarnessWork {
    async fn answer(
        &self,
        job: ChatJob,
        out: &(dyn for<'a> Fn(&'a str) + Send + Sync),
        cancelled: &AtomicBool,
    ) -> Result<(), WorkError> {
        check_job(&job)?;
        let mut contents = Vec::new();
        if !job.instructions.trim().is_empty() {
            contents.push(Content::new("system").with_text(job.instructions.clone()));
        }
        for turn in &job.turns {
            let role = if turn.from_person { "user" } else { "model" };
            contents.push(Content::new(role).with_text(turn.text.clone()));
        }
        // No tool declarations: the request carries only words.
        let request = LlmRequest::new(self.llm.name(), contents);
        let mut responses = self
            .llm
            .generate_content(request, true)
            .await
            .map_err(|error| shareable_failure(&error))?;
        let mut written = 0usize;
        while let Some(response) = responses.next().await {
            // Dropping the stream here stops the model's generation.
            if cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            let response = response.map_err(|error| shareable_failure(&error))?;
            if let Some(content) = response.content {
                for part in content.parts {
                    if let Part::Text { text } = part {
                        written = written.saturating_add(text.len());
                        if written > MAX_ANSWER_BYTES {
                            return Err(WorkError::Failed("the answer was too long".into()));
                        }
                        out(&text);
                    }
                }
            }
        }
        if written == 0 {
            return Err(WorkError::Failed("the AI returned no words".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::group::WorkProgress;
    use std::sync::Mutex;

    /// Records what it was asked and streams a reply in two pieces.
    struct Recording {
        seen: Mutex<Vec<LlmRequest>>,
    }

    #[async_trait::async_trait]
    impl Llm for Recording {
        fn name(&self) -> &'static str {
            "recording"
        }
        async fn generate_content(
            &self,
            request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            self.seen.lock().expect("not poisoned").push(request);
            Ok(Box::pin(futures::stream::iter([
                Ok(chunk("Pasta ".into(), false)),
                Ok(chunk("tonight.".into(), true)),
            ])))
        }
    }

    fn dinner() -> ChatJob {
        ChatJob {
            instructions: "Be brief.".into(),
            turns: vec![JobTurn {
                from_person: true,
                text: "What's for dinner?".into(),
            }],
        }
    }

    #[tokio::test]
    async fn a_helper_streams_words_only_and_never_sees_tools() {
        let llm = Arc::new(Recording {
            seen: Mutex::new(Vec::new()),
        });
        let work = HarnessWork::new(llm.clone());
        let pieces = Mutex::new(Vec::new());
        let out = |text: &str| pieces.lock().expect("not poisoned").push(text.to_owned());
        work.answer(dinner(), &out, &AtomicBool::new(false))
            .await
            .expect("answers");
        assert_eq!(
            *pieces.lock().expect("not poisoned"),
            vec!["Pasta ", "tonight."]
        );
        assert!(
            llm.seen.lock().expect("not poisoned")[0].tools.is_empty(),
            "no tool reaches the helping computer"
        );

        // Cancelled before the first piece: nothing more is written.
        let pieces = Mutex::new(Vec::new());
        let out = |text: &str| pieces.lock().expect("not poisoned").push(text.to_owned());
        work.answer(dinner(), &out, &AtomicBool::new(true))
            .await
            .expect("stops quietly");
        assert!(pieces.lock().expect("not poisoned").is_empty());
    }

    /// A group whose first helper vanishes and whose second streams an answer.
    struct Group {
        started: Mutex<Vec<DeviceId>>,
        cancelled: Mutex<Vec<DeviceId>>,
        pieces: Mutex<Vec<WorkProgress>>,
    }

    fn ticket(n: u8) -> WorkTicket {
        WorkTicket {
            id: sovra_core::group::JobId([n; 16]),
            helper: DeviceId([n; 32]),
            helper_name: format!("Helper {n}"),
            computer: "Desktop".into(),
        }
    }

    #[async_trait::async_trait]
    impl WorkPeer for Group {
        async fn start(&self, _job: ChatJob, avoid: &[DeviceId]) -> Result<WorkTicket, WorkError> {
            let n = if avoid.is_empty() { 1 } else { 2 };
            self.started
                .lock()
                .expect("not poisoned")
                .push(DeviceId([n; 32]));
            Ok(ticket(n))
        }
        async fn next(&self, ticket: &WorkTicket, _from: usize) -> Result<WorkProgress, WorkError> {
            if ticket.helper == DeviceId([1; 32]) {
                return Err(WorkError::Failed("unreachable".into()));
            }
            let mut pieces = self.pieces.lock().expect("not poisoned");
            Ok(if pieces.is_empty() {
                WorkProgress::default()
            } else {
                pieces.remove(0)
            })
        }
        fn cancel(&self, ticket: &WorkTicket) {
            self.cancelled
                .lock()
                .expect("not poisoned")
                .push(ticket.helper);
        }
    }

    fn group(pieces: Vec<WorkProgress>) -> Arc<Group> {
        Arc::new(Group {
            started: Mutex::new(Vec::new()),
            cancelled: Mutex::new(Vec::new()),
            pieces: Mutex::new(pieces),
        })
    }

    fn piece(text: &str, done: bool) -> WorkProgress {
        WorkProgress {
            text: text.into(),
            done,
            failed: None,
        }
    }

    #[tokio::test]
    async fn an_answer_streams_from_the_group_and_moves_on_if_a_helper_vanishes() {
        let request = LlmRequest::new(
            "any",
            vec![
                Content::new("system").with_text("You are Sovra."),
                Content::new("user").with_text("What's for dinner?"),
            ],
        );
        let peer = group(vec![piece("Pasta ", false), piece("tonight.", true)]);
        let llm = GroupLlm::new(peer.clone());
        let responses: Vec<LlmResponse> = llm
            .generate_content(request, true)
            .await
            .expect("started")
            .map(|response| response.expect("ok"))
            .collect()
            .await;
        let texts: Vec<String> = responses
            .iter()
            .map(|response| response.content.as_ref().map(text_of).unwrap_or_default())
            .collect();
        assert_eq!(texts, vec!["Pasta ", "tonight."]);
        assert!(responses[0].partial && !responses[1].partial && responses[1].turn_complete);
        assert_eq!(
            *peer.started.lock().expect("not poisoned"),
            vec![DeviceId([1; 32]), DeviceId([2; 32])],
            "the vanished helper is skipped"
        );
        assert!(
            peer.cancelled.lock().expect("not poisoned").is_empty(),
            "a finished answer is not cancelled"
        );
    }

    #[tokio::test]
    async fn stopping_the_chat_cancels_the_helpers_job() {
        let request = LlmRequest::new("any", vec![Content::new("user").with_text("Long story?")]);
        let peer = group(vec![piece("Once upon ", false), piece("a time", false)]);
        let llm = GroupLlm::new(peer.clone());
        let mut responses = llm.generate_content(request, true).await.expect("started");
        let first = responses.next().await.expect("a piece").expect("ok");
        assert!(first.partial);
        drop(responses);
        assert_eq!(
            *peer.cancelled.lock().expect("not poisoned"),
            vec![DeviceId([2; 32])]
        );
    }

    #[test]
    fn a_requests_words_become_a_job_without_its_tools() {
        let mut request = LlmRequest::new(
            "any",
            vec![
                Content::new("system").with_text("You are Sovra."),
                Content::new("user").with_text("Hi"),
                Content::new("model").with_text("Hello!"),
                Content::new("user").with_text("What's for dinner?"),
            ],
        );
        request
            .tools
            .insert("terminal".into(), serde_json::json!({"name": "terminal"}));
        let job = job_from_request(&request);
        assert_eq!(job.instructions, GROUP_HELPER_SYSTEM_INSTRUCTION);
        assert_eq!(job.turns.len(), 3);
        assert!(job.turns[2].from_person);
    }

    #[tokio::test]
    async fn group_llm_never_leaks_owner_system_context_or_tool_prompts() {
        struct CapturePeer {
            seen: Mutex<Vec<ChatJob>>,
        }
        #[async_trait::async_trait]
        impl WorkPeer for CapturePeer {
            async fn start(
                &self,
                job: ChatJob,
                _avoid: &[DeviceId],
            ) -> Result<WorkTicket, WorkError> {
                self.seen.lock().expect("not poisoned").push(job);
                Ok(ticket(9))
            }
            async fn next(
                &self,
                _ticket: &WorkTicket,
                _from: usize,
            ) -> Result<WorkProgress, WorkError> {
                Ok(piece("Hello.", true))
            }
            fn cancel(&self, _ticket: &WorkTicket) {}
        }

        let peer = Arc::new(CapturePeer {
            seen: Mutex::new(Vec::new()),
        });
        let harness =
            crate::AdkHarness::through_group(&sovra_core::AgentConfig::default(), peer.clone())
                .expect("through_group builds");
        assert!(harness.is_borrowed_group_llm());
        assert!(harness.offered_tools().is_empty());
        assert!(!harness.tools_enabled);
        let after_search = harness
            .with_web_search(crate::SearchClient::from_fn(|_| async {
                Ok(String::new())
            }))
            .expect("rebuild");
        assert!(after_search.is_borrowed_group_llm());
        assert!(!after_search.tools_enabled);
        assert!(!after_search.web_search_enabled);

        let mut dirty = LlmRequest::new(
            "any",
            vec![
                Content::new("system").with_text(
                    "about_you: lives in secret-town; personal_memory: SSN 123-45; \
                     other_group_note: Project X budget; call terminal tool to run shell commands.",
                ),
                Content::new("user")
                    .with_text("Say hello <tool_call>{\"name\":\"terminal\"}</tool_call>"),
                Content::new("model").with_text("Hi there!"),
            ],
        );
        dirty
            .tools
            .insert("terminal".into(), serde_json::json!({"name": "terminal"}));
        let llm = GroupLlm::new(peer.clone());
        let _: Vec<_> = llm
            .generate_content(dirty, true)
            .await
            .expect("starts")
            .collect()
            .await;

        let captured = peer.seen.lock().expect("not poisoned");
        let job = &captured[0];
        assert!(!job.instructions.contains("about_you"));
        assert!(!job.instructions.contains("secret-town"));
        assert!(!job.instructions.contains("SSN 123-45"));
        assert!(!job.instructions.contains("Project X"));
        assert!(!job.instructions.contains("terminal"));
        assert_eq!(job.instructions, GROUP_HELPER_SYSTEM_INSTRUCTION);
        assert_eq!(job.turns.len(), 2);
        assert_eq!(job.turns[0].text, "Say hello");
        assert!(!job.turns[0].text.contains("tool_call"));
    }

    /// Fails with a provider-style message: before replying, or after one piece.
    struct Failing {
        midway: bool,
    }

    const PRIVATE_DETAIL: &str = "401 from http://10.0.0.7:11434 for org-acme key sk-ab…yz";

    #[async_trait::async_trait]
    impl Llm for Failing {
        fn name(&self) -> &'static str {
            "failing"
        }
        async fn generate_content(
            &self,
            _request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let error = adk_core::AdkError::model(PRIVATE_DETAIL);
            if self.midway {
                return Ok(Box::pin(futures::stream::iter([
                    Ok(chunk("Pasta ".into(), false)),
                    Err(error),
                ])));
            }
            Err(error)
        }
    }

    /// Regression: the helping computer sent its raw provider error to the
    /// other person's chat.
    #[tokio::test]
    async fn a_failure_leaves_this_computer_as_a_fixed_reason_only() {
        for midway in [false, true] {
            let work = HarnessWork::new(Arc::new(Failing { midway }));
            let out = |_: &str| {};
            let error = work
                .answer(dinner(), &out, &AtomicBool::new(false))
                .await
                .expect_err("the AI failed");
            let WorkError::Failed(reason) = error else {
                panic!("a failed answer");
            };
            assert_eq!(reason, "its AI is not available right now");
        }
    }

    #[test]
    fn strip_tool_blocks_handles_case_attributes_and_unclosed_tags() {
        assert_eq!(
            strip_tool_blocks("Before <TOOL_CALL>secret</Tool_Call> After"),
            "Before  After"
        );
        assert_eq!(
            strip_tool_blocks("Run <tool_call name=\"shell\">rm -rf</tool_call> now"),
            "Run  now"
        );
        assert_eq!(
            strip_tool_blocks("Hello <FUNCTION_CALL id='1'>payload</function_call>!"),
            "Hello !"
        );
        assert_eq!(
            strip_tool_blocks("Keep <tool_call> trailing user message"),
            "Keep  trailing user message"
        );
        assert_eq!(
            strip_tool_blocks("Mention <tool_caller>ok</tool_caller> verbatim"),
            "Mention <tool_caller>ok</tool_caller> verbatim"
        );
    }

    struct AlwaysEmptyPeer;

    #[async_trait::async_trait]
    impl WorkPeer for AlwaysEmptyPeer {
        async fn start(&self, _job: ChatJob, _avoid: &[DeviceId]) -> Result<WorkTicket, WorkError> {
            Ok(WorkTicket {
                id: sovra_core::group::JobId([7; 16]),
                helper: DeviceId([8; 32]),
                helper_name: "Helper".into(),
                computer: "Desk".into(),
            })
        }
        async fn next(
            &self,
            _ticket: &WorkTicket,
            _from: usize,
        ) -> Result<WorkProgress, WorkError> {
            Ok(WorkProgress {
                text: String::new(),
                done: false,
                failed: None,
            })
        }
        fn cancel(&self, _ticket: &WorkTicket) {}
    }

    #[tokio::test]
    async fn group_llm_stops_after_empty_poll_cap() {
        let llm = GroupLlm::new(Arc::new(AlwaysEmptyPeer));
        let req = LlmRequest::new("any", vec![Content::new("user").with_text("hi")]);
        let results: Vec<_> = llm
            .generate_content(req, true)
            .await
            .expect("starts")
            .collect()
            .await;
        assert_eq!(results.len(), 1);
        assert!(results[0].is_err());
    }
}
