//! The one group a turn may use, decided here from what is saved.
//!
//! The window says what the person chose for the chat. Whether that holds is read
//! again for every turn: the project the chat is in, and the groups this computer is
//! in now. Whatever is not certain is no group.

use std::sync::Arc;

use async_channel::Sender;
use sovra_core::chat_group::{ChatFor, ChatGroupEvent, FromGroup, Lender};
use sovra_core::group::GroupId;
use sovra_core::projects::Project;
use sovra_core::{ConversationContext, Event};

use crate::groups::GroupKnowledge;
use crate::projects::{Meetings, ProjectSession};

/// One message that is about to be answered.
pub(crate) struct Asked<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) prompt: &'a str,
    pub(crate) context: Option<&'a ConversationContext>,
    /// The person's own chat, or a linked chat of theirs. Nobody else gets a group.
    pub(crate) private_access: bool,
    /// A task that runs by itself: nobody sees the choice, or an offer.
    pub(crate) unattended: bool,
    /// The group whose words that task can hold. It reads no group's notes.
    pub(crate) task_from: Option<FromGroup>,
    /// Whether this turn reads saved details at all.
    pub(crate) remembers: bool,
}

/// What was decided for one turn.
#[derive(Default)]
pub(crate) struct TurnGroup {
    /// The notes it may read: one group's, and which of them.
    pub(crate) notes: Option<FromGroup>,
    /// What its answer, and all it saves, can hold: those notes, or what is in its
    /// project. It reads of earlier work only what this allows.
    pub(crate) holds: Option<FromGroup>,
    /// Who may answer it when this computer has no AI.
    pub(crate) lender: Lender,
    /// The chat is set to another group than its project is for.
    kept_from_project: bool,
    offer: Option<Offer>,
}

impl TurnGroup {
    /// The project as the AI of this turn may use it, if it may.
    pub(crate) fn project(
        &self,
        project: Option<Arc<ProjectSession>>,
    ) -> Option<Arc<ProjectSession>> {
        project
            .filter(|_| !self.kept_from_project)
            .map(|project| project.for_turn(self.holds))
    }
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
    pub(crate) projects: Meetings,
    pub(crate) events: Sender<Event>,
}

impl ChatGroups {
    /// Decides the group of this turn. A project is written down as that group's before
    /// any note is read. The window is told what the answer can hold, so that it is
    /// kept with the question.
    pub(crate) async fn decide(&self, asked: Asked<'_>) -> TurnGroup {
        if !asked.private_access {
            return TurnGroup::default();
        }
        let mut turn = if asked.task_from.is_some() {
            TurnGroup::default()
        } else {
            self.choose(&asked).await
        };
        turn.holds = match asked.task_from.or(turn.notes) {
            Some(holds) => Some(holds),
            None if turn.kept_from_project => None,
            None => self.project_holds(asked.session_id).await,
        };
        self.tell(asked.session_id, asked.context, turn.holds).await;
        turn
    }

    async fn choose(&self, asked: &Asked<'_>) -> TurnGroup {
        let none = TurnGroup::default();
        let Ok(book) = self.projects.book().await else {
            return none;
        };
        let project = book.of_chat(asked.session_id);
        let expected = (asked.context).and_then(ConversationContext::expected_project);
        if expected.is_some() && expected != project.map(|project| project.id.as_str()) {
            return none;
        }
        let linked = sovra_core::channel_of_session(asked.session_id).is_some();
        let lender = match asked.context {
            // An earlier version or the AI can have written a task's words from notes.
            _ if asked.unattended => Lender::Nobody,
            Some(context) => context.chosen_for().lender(project),
            // No group can be chosen for a linked chat.
            None if linked => ChatFor::Unchosen.lender(project),
            // Nobody can say what was chosen in the window.
            None => Lender::Nobody,
        };
        if (asked.context).is_some_and(|context| context.chosen_for().is_kept_from(project)) {
            return TurnGroup {
                kept_from_project: true,
                ..none
            };
        }
        let chosen = (asked.context).map_or(ChatFor::Unchosen, ConversationContext::chat_for);
        // The choice is made, and can be seen, only in a chat on this computer.
        let here = !asked.unattended && !linked;
        let chosen = if here { chosen } else { chosen.unseen() };
        if let Some(group) = chosen.group(project) {
            return TurnGroup {
                notes: self.notes_of(group, asked.session_id, project).await,
                lender,
                ..none
            };
        }
        let offer = (here && asked.remembers && chosen.is_unchosen()).then(|| Offer {
            session_id: asked.session_id.to_owned(),
            message: answered(asked.context),
            question: asked.prompt.to_owned(),
            project: project.cloned(),
        });
        TurnGroup {
            offer,
            lender,
            ..none
        }
    }

    /// The notes of `group` that a chat may read. A chat in a project gets none until
    /// it is saved that the project is this group's: without it, a chat for another
    /// group could read there what this one writes.
    async fn notes_of(
        &self,
        group: GroupId,
        session_id: &str,
        project: Option<&Project>,
    ) -> Option<FromGroup> {
        if !self.knowledge.is_in(group).await {
            return None;
        }
        let Some(project) = project else {
            let notes = FromGroup::for_chat_in(None, group);
            return Some(self.knowledge.seen_by_everyone(notes).await);
        };
        if let Err(error) = (self.projects)
            .set_for_group(project.id.clone(), group)
            .await
        {
            tracing::warn!(%error, "a project chat answers without its group's notes");
            return None;
        }
        // Whom it is shared with can have changed while it was saved.
        let holds = self.project_holds(session_id).await?;
        (holds.group == group).then_some(holds)
    }

    /// What any answer in the project of this chat can hold.
    async fn project_holds(&self, session_id: &str) -> Option<FromGroup> {
        let book = self.projects.book().await.ok()?;
        let holds = FromGroup::of_project(book.of_chat(session_id)?)?;
        Some(self.knowledge.seen_by_everyone(holds).await)
    }

    /// An answer Sovra gives from the project itself, without an AI: what it lists can
    /// have come from the project's group too.
    pub(crate) async fn project_answers(
        &self,
        session_id: &str,
        context: Option<&ConversationContext>,
    ) {
        let holds = self.project_holds(session_id).await;
        self.tell(session_id, context, holds).await;
    }

    async fn tell(
        &self,
        session_id: &str,
        context: Option<&ConversationContext>,
        holds: Option<FromGroup>,
    ) {
        if let Some(from) = holds {
            let using = ChatGroupEvent::Using {
                session_id: session_id.to_owned(),
                message: answered(context),
                from,
            };
            let _ = self.events.send(Event::ChatGroup(using)).await;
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
                .clearly_about(&offer.question, |group, space| {
                    project.is_none_or(|project| project.may_be_for(group))
                        && FromGroup::for_chat_in(project, group).reads(space)
                })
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

/// The person's message that is being answered.
fn answered(context: Option<&ConversationContext>) -> Option<String> {
    context
        .and_then(ConversationContext::current)
        .map(|input| input.id.clone())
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
        notes: Option<FromGroup>,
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
        self.knowledge.wrap(own, notes)
    }
}
