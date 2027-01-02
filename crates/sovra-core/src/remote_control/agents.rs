//! The coding agents on a paired phone: the list it shows, and the few things it may
//! do to one of them. Everything here could already be pressed in the window; naming
//! the agent instead means a phone never has to turn the window's pages to answer one,
//! and never presses a button that belongs to another agent.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{WireError, folders};
use crate::code::board::{AgentAsk, AgentBoard, AgentCard, AgentState, ChangedFile};
use crate::code::bring_in::{self, Blocked, MAX_SAVE_FILES};
use crate::code::inbox::{Delivery, QueuedMessage};
use crate::code::question::QuestionReply;
use crate::code::starting_point::StartingPoint;
use crate::code::tail::balanced_fences;
use crate::code::visible::{visible, visible_start};
use crate::code::{AgentStart, CodeAnswer, CodeCommand, MAX_REQUEST_BYTES, PermissionMode, engine};

const MAX_ID_BYTES: usize = 256;
const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_ANSWERS: usize = 16;
/// What all the waiting steps in one reply may say together. Each gets an even share,
/// so many long ones cannot outgrow a reply; a step that is cut says so.
const MAX_REQUESTS_BYTES: usize = 1024 * 1024;

/// What a phone may ask of one agent. There is no "always allow" and no way to give an
/// agent more freedom than it has: those stay with the person at the computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentOperation {
    Git(Box<crate::code::integration::Request>),
    /// Show this agent on the computer, so the Code screen is about it.
    Open {
        agent: String,
    },
    /// Change one idle agent's helper directly, without typing into the desktop.
    SetHelper {
        agent: String,
        helper: String,
    },
    /// Its news has been read on the phone.
    Seen {
        agent: String,
    },
    /// Answers one step that waits: run it this once, or don't.
    Answer {
        agent: String,
        call: String,
        allow: bool,
    },
    /// Answers its question: one list of answers per question, or none to skip.
    Reply {
        agent: String,
        call: String,
        answers: Vec<Vec<String>>,
    },
    Send {
        agent: String,
        text: String,
    },
    Stop {
        agent: String,
    },
    /// Sends the message waiting for it that the phone showed (its row's `next`) now,
    /// as **Send now** beside that message does on the computer. Refused unless that
    /// exact message is still the next one waiting, so a phone never sends words its
    /// person did not see. A phone that shipped before this act never sends it.
    SendWaiting {
        agent: String,
        message: u64,
    },
    /// **Bring into project** for an agent in its own copy (its row's `to_bring_in`).
    /// Nothing in the project changes when the work does not fit; the row's
    /// `blocked` and `copy_note` say how it went. A phone that shipped before this
    /// act never sends it, and a computer from before it refuses it.
    BringIn {
        agent: String,
    },
    /// Asks an agent in its own copy to fit its work to the project (its row's
    /// `blocked` is a clash) or to update its copy from it (its row's `behind`): a
    /// request Sovra writes, as the window's button sends it.
    FitToProject {
        agent: String,
    },
    /// **Save these changes** after the person confirmed its row's
    /// `blocked.question`: `files` must be exactly the list that row showed.
    SaveProjectChanges {
        agent: String,
        files: Vec<String>,
    },
    /// Opens a folder as a project on the computer without giving it a task yet.
    OpenProject {
        folder: String,
        /// Make a new folder of this name inside `folder` and open that.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_folder: Option<String>,
    },
    /// Starts an agent in a project on the board, or in any folder of this computer. It
    /// asks before it changes anything.
    Start {
        project: String,
        /// Make a new folder of this name inside `project` and work in that.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_folder: Option<String>,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        helper: Option<String>,
        own_copy: bool,
    },
}

impl AgentOperation {
    pub fn validate(&self) -> Result<(), WireError> {
        let id = |value: &str| {
            !value.is_empty() && value.len() <= MAX_ID_BYTES && !value.chars().any(char::is_control)
        };
        let text = |value: &str| !value.trim().is_empty() && value.len() <= MAX_TEXT_BYTES;
        let valid = match self {
            Self::Git(req) => req.valid() && folders::is_folder_path(&req.project),
            Self::Open { agent }
            | Self::Seen { agent }
            | Self::Stop { agent }
            | Self::SendWaiting { agent, .. }
            | Self::BringIn { agent }
            | Self::FitToProject { agent } => id(agent),
            Self::SetHelper { agent, helper } => {
                id(agent) && (helper == "sovra" || engine::engine(helper).is_some())
            }
            Self::SaveProjectChanges { agent, files } => {
                id(agent)
                    && (1..=MAX_SAVE_FILES).contains(&files.len())
                    && files.iter().all(|path| bring_in::safe_to_save(path))
            }
            Self::Answer { agent, call, .. } => id(agent) && id(call),
            Self::Reply {
                agent,
                call,
                answers,
            } => {
                id(agent)
                    && id(call)
                    && answers.len() <= MAX_ANSWERS
                    && answers.iter().flatten().map(String::len).sum::<usize>() <= MAX_TEXT_BYTES
            }
            Self::Send { agent, text: words } => id(agent) && text(words),
            Self::OpenProject { folder, new_folder } => {
                folders::is_folder_path(folder)
                    && new_folder
                        .as_deref()
                        .is_none_or(folders::is_new_folder_name)
            }
            Self::Start {
                project,
                new_folder,
                text: words,
                helper,
                own_copy,
            } => {
                folders::is_folder_path(project)
                    && new_folder.as_deref().is_none_or(folders::is_new_folder_name)
                    // There is nothing to copy in a folder that does not exist yet.
                    && !(new_folder.is_some() && *own_copy)
                    && text(words)
                    && helper
                        .as_deref()
                        .is_none_or(|helper| engine::engine(helper).is_some())
            }
        };
        if valid { Ok(()) } else { Err(WireError) }
    }

    /// The folder this works in and, for a new project, the name to make inside it: the
    /// runtime checks the one and makes the other before anything starts.
    pub fn folder(&self) -> Option<(&str, Option<&str>)> {
        match self {
            Self::OpenProject { folder, new_folder }
            | Self::Start {
                project: folder,
                new_folder,
                ..
            } => Some((folder, new_folder.as_deref())),
            Self::Git(_)
            | Self::Open { .. }
            | Self::SetHelper { .. }
            | Self::Seen { .. }
            | Self::Answer { .. }
            | Self::Reply { .. }
            | Self::Send { .. }
            | Self::Stop { .. }
            | Self::SendWaiting { .. }
            | Self::BringIn { .. }
            | Self::FitToProject { .. }
            | Self::SaveProjectChanges { .. } => None,
        }
    }

    /// The command this stands for, checked against what the agents are doing now. The
    /// error is for the person holding the phone.
    pub fn command(&self, board: &AgentBoard) -> Result<CodeCommand, &'static str> {
        const GONE: &str = "That session is no longer on this computer.";
        let known = |id: &str| board.get(id).filter(|card| !card.archived).ok_or(GONE);
        let waiting = |id: &str, call: &str| {
            known(id)?
                .asks
                .iter()
                .find(|ask| ask.call_id() == call)
                .ok_or("That was already answered.")
        };
        Ok(match self {
            Self::Git(req) => {
                if !board.projects().contains(&req.project) {
                    return Err("Choose a project already open on this computer.");
                }
                if !req.reviewed(board.integration.as_deref()) {
                    return Err("Refresh Git and review these branches again before continuing.");
                }
                CodeCommand::Integrate(req.clone())
            }
            Self::Open { agent } => {
                known(agent)?;
                CodeCommand::Resume {
                    session_id: agent.clone(),
                }
            }
            Self::SetHelper { agent, helper } => {
                if matches!(
                    known(agent)?.state,
                    AgentState::Working | AgentState::NeedsYou
                ) {
                    return Err(
                        "Wait for this session to finish or stop it before changing helpers.",
                    );
                }
                let engine = if helper == "sovra" {
                    None
                } else if board.ready_helpers().any(|ready| ready.id == helper) {
                    Some(helper.clone())
                } else {
                    return Err("That helper is no longer ready. Check it on the computer.");
                };
                CodeCommand::SetEngine {
                    session_id: agent.clone(),
                    engine,
                }
            }
            Self::Seen { agent } => {
                known(agent)?;
                CodeCommand::Seen {
                    session_id: agent.clone(),
                }
            }
            Self::Answer { agent, call, allow } => {
                if !matches!(waiting(agent, call)?, AgentAsk::Step { .. }) {
                    return Err("That is a question. Choose an answer.");
                }
                CodeCommand::Answer {
                    session_id: agent.clone(),
                    call_id: call.clone(),
                    answer: if *allow {
                        CodeAnswer::Allow
                    } else {
                        CodeAnswer::Decline
                    },
                }
            }
            Self::Reply {
                agent,
                call,
                answers,
            } => {
                let AgentAsk::Question { questions, .. } = waiting(agent, call)? else {
                    return Err("That step needs Allow or Decline.");
                };
                if !answers.is_empty() && answers.len() != questions.len() {
                    return Err("Answer every question, or skip them all.");
                }
                CodeCommand::AnswerQuestion {
                    session_id: agent.clone(),
                    call_id: call.clone(),
                    reply: if answers.is_empty() {
                        QuestionReply::Dismissed { note: None }
                    } else {
                        QuestionReply::Answered(answers.clone())
                    },
                }
            }
            Self::Send { agent, text } => {
                known(agent)?;
                CodeCommand::Send {
                    session_id: agent.clone(),
                    prompt: text.clone(),
                }
            }
            Self::Stop { agent } => {
                known(agent)?;
                CodeCommand::Stop {
                    session_id: agent.clone(),
                }
            }
            Self::SendWaiting { agent, message } => {
                let next = known(agent)?
                    .next_waiting
                    .as_ref()
                    .ok_or("Nothing is waiting to be sent to that session.")?;
                if next.id != *message {
                    return Err(
                        "The messages waiting for that session changed. Look at them again, then send.",
                    );
                }
                CodeCommand::SendQueued {
                    session_id: agent.clone(),
                    id: next.id,
                }
            }
            Self::BringIn { agent } => {
                let card = board.get(agent);
                bring_in::may_ask(card, false)?;
                if !card.is_some_and(|card| card.to_bring_in) {
                    return Err("There is nothing new to bring in from this session.");
                }
                CodeCommand::BringIn {
                    session_id: agent.clone(),
                    // A phone never lets a password through: that is chosen at the computer.
                    include: Vec::new(),
                }
            }
            Self::FitToProject { agent } => {
                let card = board.get(agent);
                bring_in::may_ask(card, false)?;
                // Only what the window's button offers: a clash to fit, or a copy behind
                // with nothing else in the way.
                let offered = card.is_some_and(|card| match card.blocked {
                    Some(Blocked::Clash { .. }) => true,
                    Some(Blocked::Unsaved { .. } | Blocked::Secret { .. }) => false,
                    None => card.behind,
                });
                if !offered {
                    return Err("This copy already has the project's latest work.");
                }
                CodeCommand::FitToProject {
                    session_id: agent.clone(),
                }
            }
            Self::SaveProjectChanges { agent, files } => {
                let card = known(agent)?;
                bring_in::may_save(board, &card.project)?;
                let Some(Blocked::Unsaved {
                    files: shown,
                    secret,
                }) = &card.blocked
                else {
                    return Err(bring_in::CHANGED);
                };
                // Exactly the list the row asked about, and only one a phone could be
                // shown as it is: never more than the window would save.
                let same = |a: &[String], b: &[String]| a.iter().all(|path| b.contains(path));
                if !same(files, shown)
                    || !same(shown, files)
                    || bring_in::save_question_shown_exactly(&card.project, shown, secret).is_none()
                {
                    return Err(bring_in::CHANGED);
                }
                CodeCommand::SaveProjectChanges {
                    session_id: agent.clone(),
                    files: files.clone(),
                    secret: Vec::new(),
                }
            }
            Self::OpenProject { folder, new_folder } => CodeCommand::Open {
                folder: folders::target(folder, new_folder.as_deref()),
            },
            Self::Start {
                project,
                new_folder,
                text,
                helper,
                own_copy,
            } => {
                if helper
                    .as_ref()
                    .is_some_and(|helper| !board.helpers.contains(helper))
                {
                    return Err("That helper is not set up on the computer yet.");
                }
                if helper
                    .as_ref()
                    .is_some_and(|helper| board.signed_out.contains(helper))
                {
                    return Err(
                        "That helper is not signed in on the computer yet. Sign in to it there first.",
                    );
                }
                let folder = folders::target(project, new_folder.as_deref());
                // Nobody at a phone can be asked to save a starting point, so a copy
                // that is known to need one is refused before anything is tried.
                if *own_copy && board.can_copy(&folder) == Some(false) {
                    return Err(
                        "This project has no starting point saved yet, so a session can't have its own copy of it. Start the session in the project itself.",
                    );
                }
                CodeCommand::StartAgent(AgentStart {
                    create_folder: new_folder.is_some(),
                    folder,
                    prompt: text.clone(),
                    name: None,
                    engine: helper.clone(),
                    mode: PermissionMode::Manual,
                    own_copy: *own_copy,
                    starting_point: StartingPoint::Never,
                    feature: None,
                    surface: crate::code::Surface::Transcript,
                    engine_model: None,
                })
            }
        })
    }
}

/// `{"agents": [...], "needs_you": n, "working": n, "projects": [...], "helpers": [...],
/// "helpers_to_set_up": [...], "loading": bool}`, in the board's own order. `loading`
/// means the computer is still reading its saved agents; ask again shortly.
///
/// `helpers` holds only helpers an agent can be started with now: apps that shipped
/// before `helpers_to_set_up` offer every entry of it as a choice. A project's
/// `can_copy` is left out while the computer does not know.
pub fn agents(board: &AgentBoard, limit: Option<usize>) -> Value {
    let cards = board.cards();
    let asks = cards.iter().map(|card| card.asks.len()).sum::<usize>();
    let room = (MAX_REQUESTS_BYTES / asks.max(1)).min(MAX_REQUEST_BYTES);
    let helpers = std::iter::once(json!({ "id": null, "name": engine::BUILT_IN_NAME })).chain(
        board
            .ready_helpers()
            .map(|known| json!({ "id": known.id, "name": known.name })),
    );
    let to_set_up = board.helpers_to_set_up().map(|(known, state)| {
        json!({ "id": known.id, "name": known.name, "state": state, "label": state.label() })
    });
    json!({
        "git_available": true,
        "git": board.integration.as_deref(),
        "agents": cards
            .iter()
            .take(limit.unwrap_or(super::DEFAULT_PAGE).clamp(1, super::MAX_PAGE))
            .map(|card| agent(board, card, room))
            .collect::<Vec<_>>(),
        "total": cards.len(),
        "needs_you": board.count(AgentState::NeedsYou),
        "working": board.count(AgentState::Working),
        "projects": board
            .projects()
            .iter()
            .map(|folder| {
                let mut row = json!({
                    "folder": folder,
                    "name": crate::code::board::folder_name(folder),
                    "busy": board.folder_in_use(folder),
                });
                if let Some(can_copy) = board.can_copy(folder) {
                    row["can_copy"] = json!(can_copy);
                }
                row
            })
            .collect::<Vec<_>>(),
        "helpers": helpers.collect::<Vec<_>>(),
        "helpers_to_set_up": to_set_up.collect::<Vec<_>>(),
        "loading": !board.loaded,
    })
}

fn agent(board: &AgentBoard, card: &AgentCard, room: usize) -> Value {
    let mut row = agent_row(board, card, room);
    // Only for an agent started under an overall goal, so an app that shipped
    // before features sees exactly what it always did.
    if let Some(feature) = &card.feature {
        row["feature"] = json!({ "id": feature.id, "goal": feature.goal });
    }
    row
}

fn agent_row(board: &AgentBoard, card: &AgentCard, room: usize) -> Value {
    let mut row = json!({
        "id": card.id,
        "number": card.number,
        "title": card.title,
        "project": card.project_name(),
        "project_folder": card.project,
        "branch": card.branch,
        "helper": card.helper(),
        "own_copy": card.own_copy,
        "state": card.state,
        "label": card.state.label(),
        "since_ms": card.since.0,
        "last_active_ms": card.last_active.map(|at| at.0),
        "doing": card.doing,
        "steps": card.steps,
        "plan": card.plan.map(|(done, total)| json!({ "done": done, "total": total })),
        "files_changed": card.files.len(),
        "changing_now": card.changing().len(),
        "shared_files": board.overlap_count(card),
        // Messages for it that go out by themselves, and those held for the person
        // to pass on. `next` is the one `send_waiting` sends, shown in full first.
        "waiting": card.waiting,
        "held": card.held,
        "next": card.next_waiting.as_ref().map(next_waiting),
        // Always a string, stuck or not: released phone apps fail to read the whole
        // list when it is null. A stuck agent's `doing` says what went wrong, and
        // newer apps show that first.
        "last_words": balanced_fences(&card.said_last()),
        "model": card.model,
        "thinking": crate::code::code_thinking_label(card.thinking),
        "asks": card.asks.iter().map(|waiting| ask(waiting, room)).collect::<Vec<_>>(),
    });
    // Only for an agent in its own copy, so every other row is what apps that
    // shipped before bringing work in from a phone always saw.
    if let Some(root) = card
        .linked_root()
        .or_else(|| card.own_copy.then_some(card.folder.as_str()))
    {
        row["worktree"] = json!(root);
    }
    if card.own_copy {
        row["to_bring_in"] = json!(card.to_bring_in);
        row["behind"] = json!(card.behind);
        row["blocked"] = card
            .blocked
            .as_ref()
            .map_or(Value::Null, |blocked| self::blocked(card, blocked));
        row["copy_note"] = card
            .copy_note
            .as_ref()
            .map_or(Value::Null, |(text, ok)| json!({ "text": text, "ok": ok }));
    }
    row
}

/// Why its work was not brought in, with the files, and for unsaved project changes
/// the question to confirm before `save_project_changes`. The question is left out
/// when a file cannot be shown exactly as it would be saved: then it is saved at
/// the computer.
fn blocked(card: &AgentCard, blocked: &Blocked) -> Value {
    let shown = |items: &[String], most: usize| {
        items
            .iter()
            .take(most)
            .map(|item| visible(item).into_owned())
            .collect::<Vec<_>>()
    };
    let mut value = json!({
        "words": blocked.words(&card.title),
        "files": shown(blocked.files(), MAX_SAVE_FILES),
    });
    match blocked {
        Blocked::Clash { agents, .. } => {
            value["kind"] = json!("clash");
            value["agents"] = json!(shown(agents, 3));
        }
        Blocked::Unsaved { files, secret } => {
            value["kind"] = json!("unsaved");
            value["agents"] = json!([]);
            if let Some(question) =
                bring_in::save_question_shown_exactly(&card.project, files, secret)
            {
                value["question"] = json!(question);
            }
        }
        // Released phone apps show the words, or the same words in `copy_note`, and
        // offer only to bring the work in again, which asks again.
        Blocked::Secret { .. } => {
            value["kind"] = json!("secret");
            value["agents"] = json!([]);
        }
    }
    value
}

/// The message a phone may send now with `send_waiting`: what it says, made safe to
/// show, so the person reads it before sending.
fn next_waiting(message: &QueuedMessage) -> Value {
    let (shown, missing) = visible_start(&message.text, MAX_TEXT_BYTES);
    // A cut can fall inside a code block; the rest must not be drawn as code.
    let shown = balanced_fences(&shown);
    let text = if missing > 0 {
        format!(
            "{shown}\n\n({missing} more characters are not shown here. Open the session to read them.)"
        )
    } else {
        shown
    };
    json!({
        "id": message.id,
        "held": message.delivery == Delivery::Held,
        "text": text,
    })
}

/// Says that a step changes files when the reply does not carry the change, so nobody
/// allows "Write deploy.sh" on a phone thinking that was all there is to read.
fn not_shown(changes: &[ChangedFile]) -> String {
    const NAMED: usize = 5;
    if changes.is_empty() {
        return String::new();
    }
    let mut files: Vec<String> = changes
        .iter()
        .take(NAMED)
        .map(|file| format!("{} (+{} −{})", file.path, file.added, file.removed))
        .collect();
    match changes.len().saturating_sub(NAMED) {
        0 => {}
        1 => files.push("1 more file".to_owned()),
        more => files.push(format!("{more} more files")),
    }
    format!(
        "\n\nIt changes {}. The change itself is not shown here. Open the session to read it.",
        files.join(", ")
    )
}

fn ask(ask: &AgentAsk, room: usize) -> Value {
    match ask {
        AgentAsk::Step {
            call_id,
            request,
            changes,
            why,
            ..
        } => json!({
            "kind": "step",
            "call": call_id,
            // The whole of it, line breaks and all, under the name every phone app
            // already reads: what it shows above Allow is what would run.
            "summary": request.shown(room) + &not_shown(changes),
            "why": why,
        }),
        AgentAsk::Question { call_id, questions } => json!({
            "kind": "question",
            "call": call_id,
            "questions": questions
                .iter()
                .map(|question| json!({
                    "header": question.header,
                    "question": question.question,
                    "multiple": question.multiple,
                    "options": question
                        .options
                        .iter()
                        .map(|option| json!({
                            "label": option.label,
                            "description": option.description,
                        }))
                        .collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>(),
        }),
    }
}

#[cfg(test)]
#[path = "agents_tests.rs"]
mod tests;

#[cfg(test)]
mod git_tests {
    use super::*;
    use crate::code::integration::{Report, Request};
    use std::sync::Arc;

    #[test]
    fn git_snapshots_are_the_mobile_contract_and_never_include_the_checklist() {
        let fixtures: std::collections::BTreeMap<String, Report> =
            serde_json::from_str(include_str!("../../tests/fixtures/git-operations.json")).unwrap();
        for report in fixtures.values() {
            let mut board = AgentBoard::default();
            board.apply(
                &crate::code::CodeEvent::Integration(Arc::new(report.clone())),
                crate::Timestamp(1),
            );
            let response = agents(&board, None);
            assert_eq!(response["git_available"], true);
            assert_eq!(response["git"], json!(report));
            assert!(response["git"].get("instructions").is_none());
        }
    }

    #[test]
    fn git_requires_explicit_consent_and_a_known_project() {
        let wire = json!({"act":"git","project":"/projects/garden","request":"phone-1","action":"preview","source":"feature/alerts"});
        let operation: AgentOperation = serde_json::from_value(wire).unwrap();
        operation.validate().unwrap();
        assert!(operation.command(&AgentBoard::default()).is_err());
        let mut value = json!({"act":"git","project":"/projects/garden","request":"phone-2",
            "action":"merge","source":"feature/alerts","target":"main","head":"a".repeat(40),
            "tip":"b".repeat(40),"instructions":"Check the small screen."});
        let read = |v: Value| serde_json::from_value::<AgentOperation>(v).unwrap();
        assert!(read(value.clone()).validate().is_err());
        value["confirmed"] = json!(true);
        read(value.clone()).validate().unwrap();
        value["extra"] = json!("ignored?");
        assert!(serde_json::from_value::<AgentOperation>(value).is_err());
        let list = AgentOperation::Git(Box::new(Request::read(
            "/projects/garden",
            "phone-3".into(),
            None,
        )));
        assert_eq!(json!(list)["action"], "list");
    }
}
