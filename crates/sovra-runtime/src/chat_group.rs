//! The one group a turn may use, decided here from what is saved.
//!
//! The window says what the person chose for the chat. Whether that holds is read
//! again for every turn: the project the chat is in, and the groups this computer is
//! in now. Whatever is not certain is no group.

use std::sync::Arc;

use async_channel::Sender;
use sovra_core::chat_group::{ChatFor, ChatGroupEvent, may_use};
use sovra_core::group::GroupId;
use sovra_core::projects::Project;
use sovra_core::{ConversationContext, Event};

use crate::groups::GroupKnowledge;
use crate::projects::ProjectGate;

/// One message that is about to be answered.
pub(crate) struct Asked<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) prompt: &'a str,
    pub(crate) context: Option<&'a ConversationContext>,
    /// The person's own chat, or a linked chat of theirs. Nobody else gets a group.
    pub(crate) private_access: bool,
    /// A task that runs by itself: nobody sees the choice, or an offer.
    pub(crate) unattended: bool,
    /// Whether this turn reads saved details at all.
    pub(crate) remembers: bool,
}

/// What was decided for one turn.
#[derive(Default)]
pub(crate) struct TurnGroup {
    pub(crate) group: Option<GroupId>,
    offer: Option<Offer>,
}

/// A question that no group was used for, to look at beside the answer.
struct Offer {
    session_id: String,
    message: Option<String>,
    question: String,
    project: Option<Project>,
}

#[derive(Clone)]
pub(crate) struct ChatGroups {
    pub(crate) knowledge: GroupKnowledge,
    pub(crate) projects: ProjectGate,
    pub(crate) events: Sender<Event>,
}

impl ChatGroups {
    /// Decides the group of this turn and tells the window when there is one, so the
    /// answer is known as made with that group's notes.
    pub(crate) async fn decide(&self, asked: Asked<'_>) -> TurnGroup {
        if !asked.private_access {
            return TurnGroup::default();
        }
        let Ok(book) = self.projects.book().await else {
            return TurnGroup::default();
        };
        let project = book.of_chat(asked.session_id);
        let expected = (asked.context).and_then(ConversationContext::expected_project);
        if expected.is_some() && expected != project.map(|project| project.id.as_str()) {
            return TurnGroup::default();
        }
        let chosen = (asked.context).map_or(ChatFor::Unchosen, ConversationContext::chat_for);
        // The choice is made, and can be seen, only in a chat on this computer.
        let here = !asked.unattended && sovra_core::channel_of_session(asked.session_id).is_none();
        let chosen = if here { chosen } else { chosen.unseen() };
        let message = (asked.context)
            .and_then(ConversationContext::current)
            .map(|input| input.id.clone());
        let session_id = asked.session_id.to_owned();
        if let Some(group) = chosen.group(project) {
            if !self.knowledge.is_in(group).await {
                return TurnGroup::default();
            }
            if asked.remembers {
                let using = ChatGroupEvent::Using {
                    session_id,
                    message,
                    group,
                };
                let _ = self.events.send(Event::ChatGroup(using)).await;
            }
            return TurnGroup {
                group: Some(group),
                offer: None,
            };
        }
        TurnGroup {
            group: None,
            offer: (here && asked.remembers && chosen.is_unchosen()).then(|| Offer {
                session_id,
                message,
                question: asked.prompt.to_owned(),
                project: project.cloned(),
            }),
        }
    }

    /// Looks, beside the answer, whether a group has something about a question that
    /// used none. It reads what is already on this computer and asks nobody, and what
    /// it finds goes to the window and not to an AI.
    pub(crate) fn look(&self, tasks: &mut tokio::task::JoinSet<()>, turn: TurnGroup) {
        let Some(offer) = turn.offer else {
            return;
        };
        let this = self.clone();
        tasks.spawn(async move {
            let project = offer.project.as_ref();
            let groups = this
                .knowledge
                .clearly_about(&offer.question, |group| may_use(project, group))
                .await;
            if groups.is_empty() {
                return;
            }
            let found = ChatGroupEvent::Found {
                session_id: offer.session_id,
                message: offer.message,
                groups,
            };
            let _ = this.events.send(Event::ChatGroup(found)).await;
        });
    }
}

/// The one way a chat reads saved details: the person's own, and one group's.
pub(crate) struct ChatMemory<'a> {
    pub(crate) store: Option<&'a Arc<dyn sovra_core::MemoryStore>>,
    pub(crate) control: &'a crate::remembering::MemoryControl,
    pub(crate) semantics: Option<Arc<crate::memory_semantic::SemanticMemory>>,
    pub(crate) knowledge: &'a GroupKnowledge,
}

impl ChatMemory<'_> {
    /// `None` for anyone who is not the person, and while remembering is off.
    pub(crate) fn reader(
        &self,
        session_id: &str,
        private_access: bool,
        group: Option<GroupId>,
    ) -> Option<Arc<dyn sovra_core::MemoryReader>> {
        if !private_access {
            return None;
        }
        let own = crate::recalling::reader(
            self.store,
            self.control,
            self.semantics.clone(),
            crate::projects::Viewer::Chat(session_id.to_owned()),
        );
        self.knowledge.wrap(own, group)
    }
}
