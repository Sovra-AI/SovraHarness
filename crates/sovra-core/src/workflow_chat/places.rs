//! Which chat a run talks in, and the names of the lines it writes about a
//! question.
//!
//! A run talks where a person would look for it: in the chat it was started
//! from, or else in the one its workflow was built in or last run from, or else
//! in the workflow's own chat. A chat it may not write in is passed over, and
//! one that was deleted is never made again.

use super::workflow_chat_id;
use crate::workflow_runs::QuestionRow;
use crate::workflows::{OwnAnswer, RunId, WaitId, WorkflowId, own_answer};
use crate::{ChatMessage, ChatThread, channel_of_session};

/// A line a workflow wrote into a chat, for a window that is open.
///
/// It is saved in that chat before it is sent. It starts and ends no reply: a
/// reply that is being written there goes on under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowLine {
    /// The chat it stands in. A window that does not have that chat leaves the
    /// line out.
    pub chat: String,
    pub line: ChatMessage,
    /// The line it stands directly under, as an answer does under its question.
    /// `None`, or a line that is not there, is the end of the chat.
    pub after: Option<String>,
}

/// The chats a run may talk in before its workflow's own, the best first.
///
/// `started_from` and `home` are as [`chat_to_talk_in`] takes them.
pub fn places_to_talk_in<'a>(
    started_from: Option<&'a str>,
    home: Option<&'a str>,
) -> impl Iterator<Item = &'a str> {
    let home = home.filter(|home| Some(*home) != started_from);
    started_from.into_iter().chain(home)
}

/// Whether a workflow may write into `chat`, as far as the chat itself says.
/// One that answers somebody on a messaging service holds what was said to
/// them, and nothing else.
pub fn is_open_to_workflows(chat: &ChatThread) -> bool {
    chat.is_active() && channel_of_session(&chat.id).is_none()
}

/// The chat a run of `workflow` talks in.
///
/// `started_from` is the chat the run was started from
/// ([`RunState::chat`](crate::workflows::RunState::chat)) and `home` the one its
/// workflow was built in or last run from
/// ([`DeskRecord::home_chat`](crate::workflow_desk::DeskRecord::home_chat)).
/// `may_talk_in` says whether a chat is there and nobody else reads it.
pub fn chat_to_talk_in(
    workflow: &WorkflowId,
    started_from: Option<&str>,
    home: Option<&str>,
    may_talk_in: impl Fn(&str) -> bool,
) -> String {
    places_to_talk_in(started_from, home)
        .find(|chat| may_talk_in(chat))
        .map_or_else(|| workflow_chat_id(workflow), str::to_owned)
}

/// The id of the line that asks a question. It is made from the question, so
/// one asked again after a crash is the same line.
pub fn question_line_id(run: &RunId, wait: &WaitId) -> String {
    format!("workflow-question-{run}:{}", wait.key())
}

const ANSWER_LINE: &str = "workflow-answer-";

/// The id of the line that says how a question was answered.
pub fn answer_line_id(run: &RunId, wait: &WaitId) -> String {
    format!("{ANSWER_LINE}{run}:{}", wait.key())
}

/// What the person answered, when `line` is the one that says so.
///
/// It is for a screen, which shows it as the person's own words. It stays a line of
/// the workflow all the same: no AI takes it for something the person asks of it.
pub fn own_answer_in(line: &ChatMessage) -> Option<OwnAnswer> {
    (super::is_workflow_line(line) && line.id.starts_with(ANSWER_LINE))
        .then(|| own_answer(&line.text))
        .flatten()
}

impl QuestionRow {
    /// The id of the line this question is in [`Self::chat`].
    pub fn line_id(&self) -> String {
        question_line_id(&self.run, &self.wait)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::StepId;

    #[test]
    fn a_run_talks_where_it_was_started_then_at_home_then_in_its_own_chat() {
        let workflow = WorkflowId::from("w");
        let talks = |from: Option<&str>, home: Option<&str>, gone: &[&str]| {
            chat_to_talk_in(&workflow, from, home, |chat| !gone.contains(&chat))
        };
        assert_eq!(talks(Some("chat-1"), Some("chat-2"), &[]), "chat-1");
        assert_eq!(talks(None, Some("chat-2"), &[]), "chat-2");
        assert_eq!(talks(Some("chat-1"), Some("chat-2"), &["chat-1"]), "chat-2");
        let own = workflow_chat_id(&workflow);
        assert_eq!(talks(None, None, &[]), own);
        assert_eq!(talks(Some("chat-1"), Some("chat-1"), &["chat-1"]), own);
    }

    #[test]
    fn a_deleted_chat_and_one_that_answers_somebody_else_are_no_place_to_talk_in() {
        let mut chat = ChatThread::new("chat-1", crate::Timestamp(1));
        assert!(is_open_to_workflows(&chat));
        chat.deleted_at = Some(crate::Timestamp(2));
        assert!(!is_open_to_workflows(&chat));
        for answers in [
            crate::connections::telegram_session_id("42"),
            crate::connections::whatsapp_session_id("123@s.whatsapp.net"),
        ] {
            assert!(!is_open_to_workflows(&ChatThread::new(
                answers,
                crate::Timestamp(1)
            )));
        }
    }

    #[test]
    fn a_question_and_its_answer_are_two_lines_that_keep_their_names() {
        let run = RunId::from("run-1");
        let wait = WaitId::question(&StepId::from("ask"), 1);
        let asked = question_line_id(&run, &wait);
        assert_eq!(asked, question_line_id(&run, &wait));
        assert_ne!(asked, answer_line_id(&run, &wait));
        let second = WaitId::question(&StepId::from("ask"), 2);
        assert_ne!(asked, question_line_id(&run, &second));
        assert_ne!(asked, question_line_id(&RunId::from("run-2"), &wait));
    }

    #[test]
    fn only_the_line_about_an_answer_is_shown_as_the_persons_own() {
        let workflow = WorkflowId::from("w");
        let wait = WaitId::question(&StepId::from("ask"), 1);
        let answered = answer_line_id(&RunId::from("run-1"), &wait);
        let line = |id: &str, text: &str| {
            super::super::workflow_chat_line(&workflow, id, text, crate::Timestamp(1))
        };
        let own = own_answer_in(&line(&answered, "You said \"Because.\"."));
        assert_eq!(own.map(|own| own.words).as_deref(), Some("Because."));
        // A workflow can say the same words. Then they are the workflow's.
        assert_eq!(own_answer_in(&line("line-1", "You said yes.")), None);
        // And so can an AI, whatever its line is called.
        let mut told = line(&answered, "You said yes.");
        told.speaker = None;
        assert_eq!(own_answer_in(&told), None);
    }
}
