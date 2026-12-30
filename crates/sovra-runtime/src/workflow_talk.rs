//! Writes what a workflow says where the person would look for it: in the chat
//! its run was started from, else in the chat it was built in or last run from,
//! else in a chat of its own.
//!
//! Which of these is right is the core's rule
//! ([`sovra_core::workflow_chat::places_to_talk_in`]), and whether one is still
//! there is seen by the one owner of saved chats, at the moment the line is
//! written. This file knows the one thing neither can: whether other people
//! may read a chat, because its project is shared with them.

use sovra_core::workflows::WorkflowId;
use sovra_core::{ChatMessage, Timestamp};

use crate::chat_history::{ChatLines, HearsWritten, Places};
use crate::groups::GroupKnowledge;
use crate::projects::ProjectGate;
use crate::workflow_desk::DeskReader;

/// One line, and whose it is.
pub(crate) struct Saying {
    pub(crate) workflow: WorkflowId,
    /// The workflow's title, for its own chat when this line is the first there.
    pub(crate) title: String,
    /// The chat its run was started from.
    pub(crate) started_from: Option<String>,
    pub(crate) line: ChatMessage,
    /// The line it belongs directly under, as an answer does under its
    /// question.
    pub(crate) under: Option<String>,
    pub(crate) at: Timestamp,
}

/// The way for a workflow to say something in a chat.
#[derive(Clone)]
pub(crate) struct WorkflowTalk {
    chats: ChatLines,
    /// `None` knows of no chat but the workflow's own.
    knows: Option<Knows>,
}

#[derive(Clone)]
struct Knows {
    desk: DeskReader,
    projects: ProjectGate,
    groups: GroupKnowledge,
}

impl WorkflowTalk {
    pub(crate) const fn new(
        chats: ChatLines,
        desk: DeskReader,
        projects: ProjectGate,
        groups: GroupKnowledge,
    ) -> Self {
        Self {
            chats,
            knows: Some(Knows {
                desk,
                projects,
                groups,
            }),
        }
    }

    /// Every workflow talks in its own chat, whatever chat its run names.
    #[cfg(test)]
    pub(crate) const fn in_own_chats(chats: ChatLines) -> Self {
        Self { chats, knows: None }
    }

    /// A person pressed **Run** in this chat, so it is there to talk in, also
    /// when nothing was sent in it yet.
    pub(crate) fn pressed_in(&self, chat: String) {
        self.chats.pressed_in(chat);
    }

    /// Hands the line to the owner of saved chats, which answers once it is
    /// saved. `None` means chats have stopped and it was not taken in.
    pub(crate) async fn say(&self, saying: Saying) -> Option<HearsWritten> {
        let Saying {
            workflow,
            title,
            started_from,
            line,
            under,
            at,
        } = saying;
        let (started_from, home) = match &self.knows {
            Some(knows) => knows.chats_for(&workflow, started_from).await,
            None => (None, None),
        };
        let places = Places {
            workflow,
            title,
            started_from,
            home,
        };
        match under {
            Some(under) => self.chats.say_under(under, places, line, at),
            None => self.chats.say(places, line, at),
        }
    }
}

impl Knows {
    /// The chat the run was started from and the workflow's home chat, without
    /// one that other people may read.
    async fn chats_for(
        &self,
        workflow: &WorkflowId,
        started_from: Option<String>,
    ) -> (Option<String>, Option<String>) {
        let started_from = self.unless_shared(started_from).await;
        let home = self
            .unless_shared(self.desk.home_chat(workflow).await)
            .await;
        (started_from, home)
    }

    async fn unless_shared(&self, chat: Option<String>) -> Option<String> {
        let chat = chat?;
        // Which project it is in is not known until the projects are open.
        let book = self.projects.book().await.ok()?;
        let shared = match book.of_chat(&chat) {
            Some(project) => {
                project.joined.is_some() || self.groups.holds_project(&project.id).await
            }
            None => false,
        };
        (!shared).then_some(chat)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sovra_core::projects::{JoinedProject, Project, ProjectBook};
    use sovra_core::workflow_chat::{workflow_chat_id, workflow_chat_line};
    use sovra_core::workflow_desk::{DeskCommand, DeskEvent, Proposer};
    use sovra_core::workflows::builtin_actions;
    use sovra_core::{ChatThread, MemoryStore};

    use super::*;
    use crate::artifacts::ArtifactRuntime;
    use crate::chat_history::ChatHistoryRuntime;
    use crate::chat_history::tests::Broken;
    use crate::workflow_desk::{DeskTells, ShortcutLink, WorkflowDesk};
    use crate::workflows::LiveActions;

    fn office_move(chats: &[&str]) -> Project {
        serde_json::from_value(serde_json::json!({
            "id": "office",
            "revision": 1,
            "name": "Office move",
            "chats": chats,
            "created_at": 1,
            "updated_at": 1,
        }))
        .expect("a project")
    }

    /// The Hello of a person who is in a chat of their project lands there. As
    /// soon as other people have the project too, it does not.
    #[tokio::test]
    async fn a_run_talks_in_a_chat_of_a_project_until_that_is_shared() {
        let folder = tempfile::tempdir().unwrap();
        let handle = tokio::runtime::Handle::current();
        let (events, _seen) = async_channel::unbounded();
        let store = Broken::mended();
        let saved = store.clone() as Arc<dyn MemoryStore>;
        let mut chats = ChatHistoryRuntime::start(Some(saved), events.clone(), &handle);
        let desk = WorkflowDesk::start(
            None,
            ArtifactRuntime::new(None, events.clone(), folder.path().into(), None),
            None,
            LiveActions::fixed(builtin_actions()),
            crate::workflow_door::WorkflowDoor::open(),
            DeskTells {
                events,
                turned_off: async_channel::unbounded().0,
                shortcuts: ShortcutLink::pair().1,
            },
            &handle,
        );
        let projects = ProjectGate::default();
        let talk = WorkflowTalk::new(
            chats.lines(),
            desk.reader(),
            projects.clone(),
            GroupKnowledge::default(),
        );
        for chat in ["chat-1", "chat-2"] {
            chats.save(Box::new(ChatThread::new(chat, Timestamp(1))));
        }
        // The workflow was made in one chat, and is run from another.
        let made = desk
            .person()
            .carry_out(DeskCommand::CreateDraft {
                request_id: 1,
                title: "Say hello".into(),
                description: String::new(),
                by: Proposer::Person,
                chat: Some("chat-2".into()),
            })
            .await;
        let DeskEvent::Created { view, .. } = made else {
            panic!("a draft is made: {made:?}");
        };
        let mut number = 0;
        let mut lands_in = async |from: Option<&str>| {
            number += 1;
            let line = workflow_chat_line(&view.id, format!("l-{number}"), "Hello", Timestamp(5));
            let saying = Saying {
                workflow: view.id.clone(),
                title: "Say hello".into(),
                started_from: from.map(str::to_owned),
                line,
                under: None,
                at: Timestamp(5),
            };
            let heard = talk.say(saying).await.expect("it is taken in");
            heard.await.expect("answered").expect("written").chat
        };

        projects.set(ProjectBook::new(vec![office_move(&["chat-1"])]));
        assert_eq!(lands_in(Some("chat-1")).await, "chat-1");
        assert_eq!(lands_in(None).await, "chat-2", "where it was made");

        // Added from a group: everybody in that has it.
        let shared = |chats: &[&str]| {
            let mut project = office_move(chats);
            project.joined = Some(JoinedProject {
                shared: "version-1".into(),
                by: "Sam".into(),
                note: "/home/sam/office.md".into(),
                written: String::new(),
            });
            ProjectBook::new(vec![project])
        };
        projects.set(shared(&["chat-1"]));
        assert_eq!(lands_in(Some("chat-1")).await, "chat-2");
        projects.set(shared(&["chat-1", "chat-2"]));
        let own = workflow_chat_id(&view.id);
        assert_eq!(lands_in(Some("chat-1")).await, own);
        assert_eq!(store.lines("chat-1").unwrap(), ["Hello"]);
        chats.stop().await;
    }
}
