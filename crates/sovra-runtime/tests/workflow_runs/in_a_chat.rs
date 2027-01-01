//! What a run asks stands in the chat the person is in, and so does what they
//! answered. What a workflow says there is in `workflow_talk.rs` and, with the
//! real actions and the real database, in the app's own tests.

use sovra_core::workflow_chat::workflow_chat_id;
use sovra_core::{ChatMessage, ChatThread, Timestamp};

use super::*;

const CHAT: &str = "chat-1";

impl Computer {
    fn lines(&self, chat: &str) -> Vec<String> {
        let (_, saved) = self.saved.as_ref().expect("chats are kept");
        let thread = saved.chat(chat);
        let messages = thread.into_iter().flat_map(|thread| thread.messages);
        messages.map(|line| line.text.clone()).collect()
    }
}

impl Screen {
    /// The person says something in the chat, and the window saves it.
    fn talks(&self) {
        let mut thread = ChatThread::new(CHAT, Timestamp(1));
        thread
            .messages
            .push(ChatMessage::user("me-1", "Good morning", "now"));
        self.client
            .send(Command::SaveChatThread {
                thread: Box::new(thread),
            })
            .expect("the runtime takes it");
    }

    fn run_from(&mut self, view: &WorkflowView, press: &str, chat: Option<&str>) -> RunId {
        self.send(WorkflowCommand::RunNow {
            workflow: view.id.clone(),
            seen: view.hash,
            press: press.into(),
            by: PersonAt::ThisComputer,
            scheduled_too: false,
            agreed: false,
            chat: chat.map(str::to_owned),
        });
        self.starts()
    }

    /// The question of `run`, once it says which chat it stands in.
    fn question_in_a_chat(&mut self, run: &RunId) -> (QuestionRow, String) {
        let run = run.clone();
        self.until("the question to stand in a chat", move |screen| {
            let mut asked = screen.runs.questions.iter();
            let question = asked.find(|question| question.run == run)?;
            Some((question.clone(), question.chat.clone()?))
        })
    }
}

#[test]
fn a_question_and_its_answer_stand_in_the_chat_the_run_was_started_from() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let view = screen.asking_workflow("Paid ones");
    screen.talks();
    let run = screen.run_from(&view, "press-1", Some(CHAT));
    let (question, chat) = screen.question_in_a_chat(&run);
    assert_eq!(chat, CHAT);
    assert_eq!(computer.lines(CHAT), ["Good morning", "Go ahead?"]);
    // The row leads to the line, so an answer can be given right there.
    let (_, saved) = computer.saved.as_ref().unwrap();
    let line = saved.chat(CHAT).unwrap().messages[1].id.clone();
    assert_eq!(line, question.line_id());
    screen.close();

    // After a restart it is asked there still, and once.
    let mut screen = computer.start();
    let (question, chat) = screen.question_in_a_chat(&run);
    assert_eq!(chat, CHAT);
    screen.answer(&question, Answer::Yes);
    wait_for("the answer to stand under it", || {
        computer.lines(CHAT).len() == 3
    });
    assert_eq!(
        computer.lines(CHAT),
        ["Good morning", "Go ahead?", "You said yes."]
    );
    assert_eq!(
        computer.lines(workflow_chat_id(&view.id).as_str()),
        [""; 0],
        "and nowhere else"
    );
    screen.quiet();

    // The chat is the workflow's home from here on: a run nobody started from
    // a chat asks there too.
    let run = screen.run_from(&view, "press-2", None);
    let (question, chat) = screen.question_in_a_chat(&run);
    assert_eq!(chat, CHAT);
    // Deleted, it is passed over, and the workflow has a chat of its own.
    screen.answer(&question, Answer::No);
    wait_for("the second answer", || computer.lines(CHAT).len() == 5);
    screen
        .client
        .send(Command::DeleteChatThread {
            session_id: CHAT.into(),
        })
        .expect("the runtime takes it");
    screen.quiet();
    let run = screen.run_from(&view, "press-3", Some(CHAT));
    let (_, chat) = screen.question_in_a_chat(&run);
    assert_eq!(chat, workflow_chat_id(&view.id));
    assert_eq!(computer.lines(CHAT).len(), 5, "nothing is added to it");
    screen.close();
}

/// Nothing in a try is real, so nothing of it is said where the person talks.
#[test]
fn a_try_writes_in_no_chat() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    screen.talks();
    let view = screen.asking_workflow("Paid ones");
    let run = screen.run_from(&view, "press-1", Some(CHAT));
    let (question, _) = screen.question_in_a_chat(&run);
    screen.answer(&question, Answer::Yes);
    wait_for("the answer to stand under it", || {
        computer.lines(CHAT).len() == 3
    });
    screen.quiet();
    screen.try_it(&view);
    screen.close();
    assert_eq!(computer.lines(CHAT).len(), 3);
    assert_eq!(computer.lines(&workflow_chat_id(&view.id)), [""; 0]);
}
