//! The one group a turn may use, decided here from what is saved.
//!
//! The window says what the person chose for the chat. Whether that holds is read
//! again for every turn: the project the chat is in, and the groups this computer is
//! in now. Whatever is not certain is no group.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_channel::Sender;
use sovra_core::chat_group::{
    ChatFor, ChatGroupEvent, FromGroup, Lender, SeenBy, fits_project, may_read, why_left_out,
};
use sovra_core::group::{GroupId, Space};
use sovra_core::projects::{Project, ProjectBook};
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

/// What one turn may read of its group, and what its answer can hold by now.
///
/// They are two things. Where nobody else sees what is written, the turn reads as the
/// person does. The mark of what it writes names those who have seen all that was read
/// for it, so it gets narrower with what the AI looks up, and the window is told each time.
#[derive(Clone, Default)]
pub(crate) struct TurnMark(Arc<Marked>);

#[derive(Default)]
struct Marked {
    reads: Option<FromGroup>,
    holds: Mutex<Option<FromGroup>>,
    /// The groups this computer is in, as far as they were asked for.
    mine: Option<BTreeSet<GroupId>>,
    told: Option<Told>,
}

/// Whom the mark is told to: the window keeps it with the message that is answered.
struct Told {
    /// Never full, so a mark that gets narrower is not lost.
    events: Sender<Event>,
    session_id: String,
    message: Option<String>,
}

impl TurnMark {
    fn lock(&self) -> MutexGuard<'_, Option<FromGroup>> {
        (self.0.holds.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// The mark of what is written now.
    pub(crate) fn holds(&self) -> Option<FromGroup> {
        *self.lock()
    }

    /// Whether this turn may read what has this mark. It is not read by asking.
    pub(crate) fn allows(&self, mark: Option<FromGroup>) -> bool {
        may_read(self.0.reads, mark)
    }

    /// The same for what is read now, so whatever is written from here on can hold it.
    pub(crate) fn may_read(&self, mark: Option<FromGroup>) -> bool {
        if !self.allows(mark) {
            return false;
        }
        let Some(mark) = mark else {
            return true;
        };
        let mut holds = self.lock();
        // What it may read is of its own group.
        let now = holds.map_or(Some(mark), |held| held.and(mark));
        if now != *holds {
            *holds = now;
            drop(holds);
            self.tell();
        }
        true
    }

    /// The same for words that others of its group wrote for the people of `space`.
    pub(crate) fn may_read_words_for(&self, space: Space) -> bool {
        self.0.reads.is_some_and(|reads| {
            self.may_read(Some(FromGroup {
                seen_by: SeenBy::only(space),
                ..reads
            }))
        })
    }

    /// Whether an AI may read and write in `project` as it is now.
    pub(crate) fn fits(&self, project: &Project) -> bool {
        fits_project(self.holds(), project)
    }

    /// What to tell the AI about work with these marks that it may not read. `None` when
    /// there is none.
    pub(crate) fn left_out(
        &self,
        marks: impl IntoIterator<Item = Option<FromGroup>>,
    ) -> Option<String> {
        let mine = |group| (self.0.mine.as_ref()).is_none_or(|mine| mine.contains(&group));
        let why: BTreeSet<_> = (marks.into_iter().flatten())
            .filter(|mark| !self.allows(Some(*mark)))
            .map(|mark| why_left_out(self.0.reads, mark, mine))
            .collect();
        (!why.is_empty()).then(|| why.into_iter().collect::<Vec<_>>().join(" "))
    }

    fn tell(&self) {
        if let Some(told) = &self.0.told
            && let Some(from) = self.holds()
        {
            let using = ChatGroupEvent::Using {
                session_id: told.session_id.clone(),
                message: told.message.clone(),
                from,
            };
            let _ = told.events.try_send(Event::ChatGroup(using));
        }
    }
}

/// A turn that reads and writes with one mark.
#[cfg(test)]
impl From<Option<FromGroup>> for TurnMark {
    fn from(mark: Option<FromGroup>) -> Self {
        Self(Arc::new(Marked {
            reads: mark,
            holds: Mutex::new(mark),
            mine: None,
            told: None,
        }))
    }
}

/// What was decided for one turn.
#[derive(Default)]
pub(crate) struct TurnGroup {
    /// The notes it may read: one group's, and which of them.
    pub(crate) notes: Option<FromGroup>,
    /// What it may read of earlier work, and what its answer and all it saves can hold:
    /// those notes, what is in its project, and what the message itself says.
    pub(crate) mark: TurnMark,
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
            .map(|project| project.for_turn(self.mark.clone()))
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
    /// One that is never full.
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
        let book = self.projects.book().await.ok();
        let project = (book.as_deref()).and_then(|book| book.of_chat(asked.session_id));
        let mut reads = match turn.notes {
            Some(notes) => Some(notes),
            None if turn.kept_from_project => None,
            None => project.and_then(FromGroup::of_project),
        };
        let mut holds = match reads {
            Some(reads) => Some(self.mark_of(reads, book.as_deref()).await),
            None => None,
        };
        // It reads the notes there were for the mark, and none that come in meanwhile.
        turn.notes = turn.notes.and(holds);
        let current = (asked.context).and_then(ConversationContext::current);
        // Nobody typed a task's words. They can be a group's that this chat is not for.
        if let Some(from) = asked
            .task_from
            .or_else(|| current.and_then(|one| one.from.as_deref().copied()))
        {
            let both = holds.and_then(|held| held.and(from));
            if both.is_none() {
                turn = TurnGroup {
                    kept_from_project: true,
                    ..TurnGroup::default()
                };
                reads = Some(from.read_by_the_person());
            }
            holds = both.or(Some(from));
        }
        turn.mark = (self.mark(asked.session_id, asked.context, reads, holds)).await;
        turn
    }

    /// What one turn reads, with the mark it begins with. The window is told.
    async fn mark(
        &self,
        session_id: &str,
        context: Option<&ConversationContext>,
        reads: Option<FromGroup>,
        holds: Option<FromGroup>,
    ) -> TurnMark {
        let mark = TurnMark(Arc::new(Marked {
            reads,
            holds: Mutex::new(holds),
            mine: Some(self.knowledge.my_groups().await),
            told: Some(Told {
                events: self.events.clone(),
                session_id: session_id.to_owned(),
                message: answered(context),
            }),
        }));
        mark.tell();
        mark
    }

    /// The mark of an answer that may be made from `reads`. Where others see what is
    /// written it is what they all see. Anywhere else it names those who have seen all
    /// that came from the group to this computer: its notes, and what others wrote in
    /// its projects. An AI can have put any of it into the work it reads here.
    async fn mark_of(&self, reads: FromGroup, book: Option<&ProjectBook>) -> FromGroup {
        if reads.seen_by != SeenBy::Me {
            return reads;
        }
        let projects = book.map_or(SeenBy::Me, |book| book.others_seen_by(reads.group));
        let notes = self.knowledge.notes_seen_by(reads.group).await;
        FromGroup {
            seen_by: notes.and(projects),
            ..reads
        }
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
            lender,
            offer,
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
            return Some(FromGroup::for_chat_in(None, group));
        };
        if let Err(error) = (self.projects)
            .set_for_group(project.id.clone(), group)
            .await
        {
            tracing::warn!(%error, "a project chat answers without its group's notes");
            return None;
        }
        // Whom it is shared with can have changed while it was saved.
        let book = self.projects.book().await.ok()?;
        let reads = FromGroup::of_project(book.of_chat(session_id)?)?;
        (reads.group == group).then_some(reads)
    }

    /// For an answer Sovra gives from the project itself, without an AI: what it lists can
    /// have come from the project's group too. It is for the person, who sees all of it.
    pub(crate) async fn project_answers(
        &self,
        session_id: &str,
        context: Option<&ConversationContext>,
    ) -> TurnMark {
        let book = self.projects.book().await.ok();
        let project = (book.as_deref()).and_then(|book| book.of_chat(session_id));
        let of = project.and_then(FromGroup::of_project);
        let holds = match of {
            Some(of) => Some(self.mark_of(of, book.as_deref()).await),
            None => None,
        };
        let reads = of.map(FromGroup::read_by_the_person);
        self.mark(session_id, context, reads, holds).await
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

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::chat_group::{LEFT_OUT, LEFT_OUT_FOR_FEWER, LEFT_OUT_FOR_GOOD};
    use sovra_core::group::OpHash;

    const FAMILY: GroupId = GroupId([1; 32]);
    const WORK: GroupId = GroupId([2; 32]);

    fn of(group: GroupId, seen_by: SeenBy) -> FromGroup {
        FromGroup { group, seen_by }
    }

    fn part(n: u8) -> SeenBy {
        SeenBy::Only(Space::Department {
            id: OpHash([n; 32]),
        })
    }

    /// A turn of this chat on a computer that is in Family, and what its window is told.
    fn turn(reads: SeenBy, holds: SeenBy) -> (TurnMark, async_channel::Receiver<Event>) {
        let (events, told) = async_channel::unbounded();
        let mark = TurnMark(Arc::new(Marked {
            reads: Some(of(FAMILY, reads)),
            holds: Mutex::new(Some(of(FAMILY, holds))),
            mine: Some([FAMILY].into()),
            told: Some(Told {
                events,
                session_id: "chat".into(),
                message: Some("question".into()),
            }),
        }));
        (mark, told)
    }

    fn told(events: &async_channel::Receiver<Event>) -> Vec<SeenBy> {
        std::iter::from_fn(|| events.try_recv().ok())
            .map(|event| match event {
                Event::ChatGroup(ChatGroupEvent::Using { message, from, .. }) => {
                    assert_eq!(message.as_deref(), Some("question"));
                    from.seen_by
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn an_answer_is_marked_with_the_fewest_who_have_seen_what_was_read_for_it() {
        let (mark, events) = turn(SeenBy::Me, SeenBy::Everyone);
        let same = mark.clone();
        let few = Some(of(FAMILY, part(7)));
        assert!(mark.allows(few), "looking whether it may");
        assert_eq!(
            (mark.holds().unwrap().seen_by, told(&events).len()),
            (SeenBy::Everyone, 0)
        );
        assert!(mark.may_read(None) && mark.may_read(Some(of(FAMILY, SeenBy::Everyone))));
        assert_eq!(told(&events), [], "nothing new");
        assert!(mark.may_read(few) && mark.may_read(few));
        assert_eq!(told(&events), [part(7)], "the window is told once");
        assert_eq!(
            same.holds(),
            few,
            "every tool of the turn has the same mark"
        );
        assert!(mark.may_read_words_for(Space::Department {
            id: OpHash([8; 32])
        }));
        assert_eq!(
            told(&events),
            [SeenBy::Me],
            "nobody but the person saw both"
        );
        assert!(!mark.may_read(Some(of(WORK, SeenBy::Everyone))));
        assert_eq!(mark.holds(), Some(of(FAMILY, SeenBy::Me)));
    }

    #[test]
    fn where_others_see_the_answer_it_reads_only_what_all_of_them_saw() {
        let (mark, events) = turn(SeenBy::Everyone, SeenBy::Everyone);
        for few in [part(7), SeenBy::Me] {
            assert!(!mark.may_read(Some(of(FAMILY, few))));
        }
        assert!(mark.may_read_words_for(Space::Group));
        assert!(!mark.may_read_words_for(Space::Department {
            id: OpHash([7; 32])
        }));
        assert_eq!(
            (mark.holds().unwrap().seen_by, told(&events).len()),
            (SeenBy::Everyone, 0)
        );
        // A turn for no group.
        let plain = TurnMark::default();
        assert!(plain.may_read(None) && !plain.may_read(Some(of(FAMILY, SeenBy::Everyone))));
        assert!(!plain.may_read_words_for(Space::Group));
    }

    #[test]
    fn the_ai_is_told_each_reason_once() {
        let (mark, _events) = turn(SeenBy::Everyone, SeenBy::Everyone);
        let fine = [None, Some(of(FAMILY, SeenBy::Everyone))];
        assert_eq!(mark.left_out(fine), None);
        let few = Some(of(FAMILY, part(7)));
        let left = Some(of(WORK, SeenBy::Everyone));
        let why = mark.left_out([few, left, few, left]).expect("both");
        for reason in [LEFT_OUT_FOR_FEWER, LEFT_OUT_FOR_GOOD] {
            assert_eq!(why.matches(reason).count(), 1, "{why}");
        }
        assert!(!why.contains(LEFT_OUT), "{why}");
    }
}
