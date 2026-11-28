//! One Code session's side of the helper's tools: the permission check, approval
//! cards, project file IO, checkpoints and commands. The helper loop itself lives in
//! `sovra-adk`; this is the [`ProjectAccess`] it calls.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_channel::Sender;
use sovra_core::Event;
use sovra_core::code::{
    AskReason, CallKind, CallState, CheckContext, CheckpointLog, CodeAnswer, CodeCall, CodeEvent,
    CodeToolOutcome, CodeToolRequest, Decision, DenyReason, FileChange, PermissionMode,
    PermissionRule, ProjectAccess, ProjectFileError, ProjectFiles, apply_edit, glob_patterns,
    number_lines, output_tail, readable, validate_todos,
};
use sovra_core::terminal::{CallStatus, HostOs, TerminalEvent};
use tokio::sync::oneshot;

use crate::terminal::CommandHost;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each critical section is a single map or value update.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// State one session shares between the runtime actor and its running turn.
#[derive(Debug)]
pub(super) struct Shared {
    pub(super) session_id: String,
    pub(super) root: String,
    pub(super) mode: Mutex<PermissionMode>,
    pub(super) rules: Vec<PermissionRule>,
    /// Approval cards waiting for an answer, by call id.
    pub(super) waiting: Mutex<HashMap<String, oneshot::Sender<CodeAnswer>>>,
    pub(super) checkpoints: Mutex<CheckpointLog>,
    /// The turn now running (or last run); checkpoints are recorded under it.
    pub(super) turn: Mutex<u32>,
}

impl Shared {
    pub(super) fn new(session_id: &str, root: &str, mode: PermissionMode) -> Self {
        Self {
            session_id: session_id.to_owned(),
            root: root.to_owned(),
            mode: Mutex::new(mode),
            rules: Vec::new(),
            waiting: Mutex::new(HashMap::new()),
            checkpoints: Mutex::new(CheckpointLog::default()),
            turn: Mutex::new(0),
        }
    }

    pub(super) fn set_mode(&self, mode: PermissionMode) {
        *lock(&self.mode) = mode;
    }

    pub(super) fn answer(&self, call_id: &str, answer: CodeAnswer) -> bool {
        lock(&self.waiting)
            .remove(call_id)
            .is_some_and(|waiting| waiting.send(answer).is_ok())
    }

    /// Declines every waiting card (Stop, archive, shutdown).
    pub(super) fn decline_all(&self) {
        for (_, waiting) in lock(&self.waiting).drain() {
            let _ = waiting.send(CodeAnswer::Decline);
        }
    }

    pub(super) fn begin_turn(&self) -> u32 {
        let mut turn = lock(&self.turn);
        *turn += 1;
        *turn
    }

    /// Whether the current turn changed files that Undo can restore.
    pub(super) fn undoable(&self) -> bool {
        let turn = *lock(&self.turn);
        lock(&self.checkpoints).turns().last() == Some(turn)
    }
}

/// The tools' view of one session for one turn.
pub(super) struct Access {
    pub(super) shared: Arc<Shared>,
    pub(super) files: Arc<dyn ProjectFiles>,
    pub(super) commands: Option<CommandHost>,
    pub(super) events: Sender<Event>,
    pub(super) serial: Arc<AtomicU64>,
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("session_id", &self.shared.session_id)
            .finish_non_exhaustive()
    }
}

/// A file change worked out before it is approved, so the card shows the diff.
struct Prepared {
    path: String,
    content: String,
    change: FileChange,
}

/// Removes a waiting card if the turn is dropped (Stop) while it waits.
struct WaitGuard<'a> {
    shared: &'a Shared,
    call_id: String,
}

impl Drop for WaitGuard<'_> {
    fn drop(&mut self) {
        lock(&self.shared.waiting).remove(&self.call_id);
    }
}

fn kind(request: &CodeToolRequest) -> CallKind {
    match request {
        CodeToolRequest::Read { .. }
        | CodeToolRequest::List { .. }
        | CodeToolRequest::Glob { .. }
        | CodeToolRequest::Grep { .. } => CallKind::Look,
        CodeToolRequest::Edit { .. } | CodeToolRequest::Write { .. } => CallKind::Change,
        CodeToolRequest::Command { .. } => CallKind::Command,
        CodeToolRequest::Todo { .. } => CallKind::Todos,
    }
}

fn ask_note(reason: AskReason) -> &'static str {
    match reason {
        AskReason::Mode => "Your permission mode asks before this.",
        AskReason::Rule => "One of your rules asks before this.",
        AskReason::OutsideProject => "This reaches outside the project folder.",
        AskReason::Unsandboxed => "Commands run on this computer without a sandbox.",
        AskReason::Risky => "This looks risky (it may delete files or need admin rights).",
    }
}

fn deny_note(reason: DenyReason) -> &'static str {
    match reason {
        DenyReason::Rule => "One of your rules blocks this.",
        DenyReason::PlanMode => {
            "Plan mode doesn't change files. Approve the plan by switching to another mode."
        }
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ProjectFileError> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| "The file operation stopped unexpectedly.".to_owned())?
        .map_err(|error| error.to_string())
}

impl Access {
    fn emit(&self, event: CodeEvent) {
        // Unbounded: never blocks, safe from drop paths.
        let _ = self.events.try_send(Event::Code(event));
    }

    fn show(&self, call: &CodeCall) {
        self.emit(CodeEvent::Call {
            session_id: self.shared.session_id.clone(),
            call: call.clone(),
        });
    }

    fn context(&self) -> CheckContext {
        CheckContext {
            mode: *lock(&self.shared.mode),
            sandboxed: false,
            os: self
                .commands
                .as_ref()
                .map_or_else(HostOs::current, CommandHost::os),
        }
    }

    /// Works out an edit or write without touching the file.
    async fn prepare(&self, request: &CodeToolRequest) -> Result<Option<Prepared>, String> {
        let (path, edit) = match request {
            CodeToolRequest::Edit {
                path,
                old,
                new,
                replace_all,
            } => (path.clone(), Some((old.clone(), new.clone(), *replace_all))),
            CodeToolRequest::Write { path, .. } => (path.clone(), None),
            _ => return Ok(None),
        };
        let files = Arc::clone(&self.files);
        let root = self.shared.root.clone();
        let relative = path.clone();
        let before = blocking(move || match files.read_text(&root, &relative) {
            Ok(text) => Ok(Some(text)),
            Err(ProjectFileError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        })
        .await?;
        let content = match (request, edit) {
            (CodeToolRequest::Write { content, .. }, _) => content.clone(),
            (_, Some((old, new, replace_all))) => {
                let current = before
                    .as_deref()
                    .ok_or_else(|| format!("{path} doesn't exist. Use write_file to create it."))?;
                apply_edit(current, &old, &new, replace_all).map_err(|error| error.to_string())?
            }
            _ => return Ok(None),
        };
        let change = FileChange::between(&path, before.as_deref(), &content);
        Ok(Some(Prepared {
            path,
            content,
            change,
        }))
    }

    async fn wait_for_answer(&self, call: &mut CodeCall) -> CodeAnswer {
        let (answer, decision) = oneshot::channel();
        lock(&self.shared.waiting).insert(call.call_id.clone(), answer);
        let _guard = WaitGuard {
            shared: &self.shared,
            call_id: call.call_id.clone(),
        };
        self.show(call);
        decision.await.unwrap_or(CodeAnswer::Decline)
    }

    async fn run(
        &self,
        request: CodeToolRequest,
        call: &mut CodeCall,
        prepared: Option<Prepared>,
    ) -> Result<String, String> {
        let root = self.shared.root.clone();
        let files = Arc::clone(&self.files);
        let rules = self.shared.rules.clone();
        let context = self.context();
        let visible = move |path: &str| readable(&rules, context, path);
        match request {
            CodeToolRequest::Read {
                path,
                offset,
                limit,
            } => {
                let text = blocking(move || files.read_text(&root, &path)).await?;
                Ok(number_lines(&text, offset, limit))
            }
            CodeToolRequest::List { path } => {
                let found = blocking(move || files.list(&root, &path)).await?;
                let mut out = String::new();
                for entry in &found.items {
                    let _ = writeln!(
                        out,
                        "{}{}",
                        entry.path,
                        if entry.is_folder { "/" } else { "" }
                    );
                }
                if found.items.is_empty() {
                    out.push_str("(empty folder)");
                }
                if found.truncated {
                    out.push_str("(more entries not shown)");
                }
                Ok(out)
            }
            CodeToolRequest::Glob { pattern } => {
                let patterns = glob_patterns(&pattern).map_err(|error| error.to_string())?;
                let found = blocking(move || files.glob(&root, "", &patterns, &visible)).await?;
                let mut out = found.items.join("\n");
                if found.items.is_empty() {
                    "No files matched.".clone_into(&mut out);
                }
                if found.truncated {
                    out.push_str("\n(more files matched; narrow the pattern)");
                }
                Ok(out)
            }
            CodeToolRequest::Grep {
                pattern,
                path,
                include,
            } => {
                let include = match include {
                    Some(glob) => glob_patterns(&glob).map_err(|error| error.to_string())?,
                    None => Vec::new(),
                };
                let found =
                    blocking(move || files.grep(&root, &path, &pattern, &include, &visible))
                        .await?;
                let mut out = String::new();
                for hit in &found.items {
                    let _ = writeln!(out, "{}:{}: {}", hit.path, hit.line, hit.text);
                }
                if found.items.is_empty() {
                    out.push_str("No matches.");
                }
                if found.truncated {
                    out.push_str("(more matches; narrow the search)");
                }
                Ok(out)
            }
            CodeToolRequest::Edit { .. } | CodeToolRequest::Write { .. } => {
                let prepared = prepared.ok_or("The change could not be prepared.")?;
                let turn = *lock(&self.shared.turn);
                let (relative, snapshot_files) = (prepared.path.clone(), Arc::clone(&files));
                let snapshot_root = root.clone();
                let before =
                    blocking(move || snapshot_files.snapshot(&snapshot_root, &relative)).await?;
                lock(&self.shared.checkpoints).record(turn, &prepared.path, before);
                let (relative, content) = (prepared.path.clone(), prepared.content);
                blocking(move || files.write(&root, &relative, content.as_bytes())).await?;
                let change = prepared.change;
                let summary = format!(
                    "{} {}: +{} −{}",
                    if change.created { "Created" } else { "Updated" },
                    change.path,
                    change.added,
                    change.removed
                );
                call.change = Some(change);
                Ok(summary)
            }
            CodeToolRequest::Command {
                command,
                timeout_secs,
                ..
            } => self.command(&command, timeout_secs, call).await,
            CodeToolRequest::Todo { .. } => Ok(String::new()),
        }
    }

    async fn command(
        &self,
        command: &str,
        timeout_secs: u64,
        call: &mut CodeCall,
    ) -> Result<String, String> {
        let host = self
            .commands
            .clone()
            .ok_or("Commands aren't available on this computer.")?;
        // Output streams through a private channel and is shown on this call's row.
        let (output_tx, output_rx) = async_channel::unbounded::<Event>();
        let (_stop, stop) = oneshot::channel();
        let dir = PathBuf::from(&self.shared.root);
        let live = {
            let mut row = call.clone();
            let events = self.events.clone();
            let session_id = self.shared.session_id.clone();
            async move {
                let mut text = String::new();
                while let Ok(event) = output_rx.recv().await {
                    if let Event::Terminal(TerminalEvent::Output { lines, partial, .. }) = event {
                        for line in lines {
                            text.push_str(&line);
                            text.push('\n');
                        }
                        let mut shown = text.clone();
                        shown.push_str(&partial);
                        row.output = output_tail(&shown);
                        let _ = events.try_send(Event::Code(CodeEvent::Call {
                            session_id: session_id.clone(),
                            call: row.clone(),
                        }));
                    }
                }
            }
        };
        let run = async {
            let result = host
                .run(
                    command,
                    &dir,
                    Duration::from_secs(timeout_secs),
                    &call.call_id,
                    &output_tx,
                    stop,
                )
                .await;
            output_tx.close();
            result
        };
        let ((status, output), ()) = tokio::join!(run, live);
        call.output = output_tail(&output);
        match status {
            CallStatus::Finished {
                exit_code: Some(0), ..
            } => Ok(format!("Exit code 0.\n{output}")),
            CallStatus::Finished { exit_code, .. } => {
                call.note = Some(match exit_code {
                    Some(code) => format!("Exited with code {code}."),
                    None => "Ended by a signal.".to_owned(),
                });
                Ok(format!(
                    "Exit code {}.\n{output}",
                    exit_code.map_or_else(|| "none (signal)".to_owned(), |c| c.to_string())
                ))
            }
            CallStatus::TimedOut { .. } => {
                call.note = Some(format!("Stopped after {timeout_secs} seconds."));
                Ok(format!("Timed out after {timeout_secs}s.\n{output}"))
            }
            CallStatus::FailedToStart { message } => Err(message),
            other => Err(format!("The command didn't finish ({other:?}).")),
        }
    }
}

#[async_trait::async_trait]
impl ProjectAccess for Access {
    fn root(&self) -> &str {
        &self.shared.root
    }

    async fn call(&self, call_id: &str, request: CodeToolRequest) -> CodeToolOutcome {
        // Model call ids repeat across turns ("call_0"), so make them unique.
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        let mut call = CodeCall {
            call_id: format!(
                "{}-{serial}",
                if call_id.is_empty() { "call" } else { call_id }
            ),
            kind: kind(&request),
            summary: request.summary(),
            state: CallState::Running,
            note: None,
            output: String::new(),
            change: None,
        };
        if let CodeToolRequest::Todo { items } = &request {
            return match validate_todos(items) {
                Ok(()) => {
                    self.emit(CodeEvent::Todos {
                        session_id: self.shared.session_id.clone(),
                        items: items.clone(),
                    });
                    CodeToolOutcome::Done("Todo list updated.".to_owned())
                }
                Err(message) => CodeToolOutcome::Failed(message),
            };
        }
        let decision = request
            .action(&self.shared.root)
            .map_or(Decision::Allow, |action| {
                sovra_core::code::decide(&self.shared.rules, &action, self.context())
            });
        if let Decision::Deny(reason) = decision {
            call.state = CallState::Refused;
            call.note = Some(deny_note(reason).to_owned());
            self.show(&call);
            return CodeToolOutcome::Refused(deny_note(reason).to_owned());
        }
        let prepared = match self.prepare(&request).await {
            Ok(prepared) => prepared,
            Err(message) => {
                call.state = CallState::Failed;
                call.note = Some(message.clone());
                self.show(&call);
                return CodeToolOutcome::Failed(message);
            }
        };
        if let Some(prepared) = &prepared {
            if prepared.change.added == 0
                && prepared.change.removed == 0
                && !prepared.change.created
            {
                call.state = CallState::Done;
                "No change: the file already has this content.".clone_into(&mut call.output);
                self.show(&call);
                return CodeToolOutcome::Done(call.output);
            }
            call.change = Some(prepared.change.clone());
        }
        if let Decision::Ask(reason) = decision {
            call.state = CallState::Asking;
            call.note = Some(ask_note(reason).to_owned());
            match self.wait_for_answer(&mut call).await {
                CodeAnswer::Decline => {
                    call.state = CallState::Declined;
                    call.note = None;
                    self.show(&call);
                    return CodeToolOutcome::Declined;
                }
                CodeAnswer::Allow | CodeAnswer::AllowEdits => call.note = None,
            }
        }
        call.state = CallState::Running;
        self.show(&call);
        let outcome = match self.run(request, &mut call, prepared).await {
            Ok(report) => {
                call.state = CallState::Done;
                if call.kind == CallKind::Look {
                    call.output = output_tail(&report);
                }
                CodeToolOutcome::Done(report)
            }
            Err(message) => {
                call.state = CallState::Failed;
                call.note = Some(message.clone());
                CodeToolOutcome::Failed(message)
            }
        };
        self.show(&call);
        outcome
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
