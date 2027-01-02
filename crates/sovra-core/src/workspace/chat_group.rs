//! The group each chat is for, as the window keeps it: the choice is saved with the
//! chat, and the groups and the offers live only as long as the window.

use super::WorkspaceState;
use crate::chat_group::{
    ChatFor, ChatGroupEvent, FromGroup, GroupOffer, NamedGroup, marks_in, meant,
};
use crate::group::GroupId;
use crate::{ChatMessage, ChatThread, ConversationContext, MessageRole};

/// Where **Run in chat** asks what a task says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskChat {
    /// In the chat that is open.
    Open,
    /// In a new one, because the open chat is for a group and the task is not.
    New,
    /// In a new one for this group: an AI wrote the task in a chat for it.
    NewFor(String),
    /// In a new one that is Just me: this computer is not in the group it was written for.
    NewForNobody,
}

impl TaskChat {
    /// What the Schedules page says beside the task when a new chat opens.
    pub fn in_words(&self) -> Option<String> {
        match self {
            Self::Open => None,
            Self::New => {
                Some("Run in chat opens a new chat. The chat you have open is for a group, or in a group's \
                 project."
                    .into())
            }
            Self::NewFor(group) => Some(format!(
                "Run in chat opens a new chat for {group}. This task was made in a chat for \
                 that group."
            )),
            Self::NewForNobody => Some(
                "Run in chat opens a new chat for Just me. This task was made in a chat for a \
                 group that this computer is not in now."
                    .into(),
            ),
        }
    }
}

impl WorkspaceState {
    /// Where **Run in chat** asks what `item` says. What an AI wrote for one group goes
    /// into no chat that may be for another, and no task goes into a group's chat.
    pub fn task_runs_in(&self, item: &crate::ScheduleItem) -> TaskChat {
        if let Some(from) = item.from_group {
            let group = self.chat_groups.named(from.group);
            return group.map_or(TaskChat::NewForNobody, |group| {
                TaskChat::NewFor(group.name.clone())
            });
        }
        let is_a_groups = |project| FromGroup::of_project(project).is_some();
        if matches!(self.chat_for(), ChatFor::Group(_))
            || self.chat_project().is_some_and(is_a_groups)
        {
            TaskChat::New
        } else {
            TaskChat::Open
        }
    }

    /// The choice of a chat that is opened for a task with this mark.
    pub(super) fn chat_of_task_from(&self, from: FromGroup) -> ChatFor {
        (self.chat_groups.named(from.group))
            .map_or(ChatFor::JustMe, |group| ChatFor::Group(group.group))
    }

    /// Opens the chat of a task when the open one is not the place for its words
    /// ([`Self::task_runs_in`]). It is a new one: what somebody typed in an empty chat
    /// and did not send would else be for the group of the task.
    pub fn open_chat_of_task(&mut self, schedule_id: &str) {
        let Some(item) = self.schedules.iter().find(|item| item.id == schedule_id) else {
            return;
        };
        let (title, from) = (item.name.clone(), item.from_group);
        let here = self.task_runs_in(item) == TaskChat::Open;
        let opened = |chat: &ChatThread| {
            chat.messages.is_empty() && chat.schedule_id.as_deref() == Some(schedule_id)
        };
        if here || self.active_thread().is_some_and(opened) {
            return;
        }
        let chat_for = from.map(|from| self.chat_of_task_from(from));
        let chat = self.open_another_chat(chat_for.unwrap_or_default()).id;
        if let Some(thread) = self.threads.iter_mut().find(|thread| thread.id == chat) {
            thread.be_of_task(schedule_id, title);
        }
    }

    /// Takes the groups this computer is in now. A chat that was for a group it left
    /// is Just me again. Gives back the chats to save.
    pub fn set_my_groups(&mut self, groups: Vec<NamedGroup>) -> Vec<String> {
        let left = self.chat_groups.now_in(groups);
        let mut changed = Vec::new();
        for thread in &mut self.threads {
            if matches!(thread.chat_for, ChatFor::Group(group) if left.contains(&group)) {
                thread.chat_for = ChatFor::Unchosen;
                changed.push(thread.id.clone());
            }
        }
        changed
    }

    /// What the person chose for the open chat.
    pub fn chat_for(&self) -> ChatFor {
        self.active_thread()
            .map_or_else(ChatFor::default, |thread| thread.chat_for)
    }

    /// The group the open chat uses. `None` is Just me.
    pub fn chat_group(&self) -> Option<&NamedGroup> {
        let group = self.chat_for().group(self.chat_project())?;
        self.chat_groups.named(group)
    }

    /// The groups the open chat can be for. In a project that is for one group, only
    /// that one. Empty for a project that came from a group Sovra cannot name.
    pub fn chat_group_choices(&self) -> impl Iterator<Item = &NamedGroup> {
        let project = self.chat_project();
        (self.chat_groups.mine().iter())
            .filter(move |mine| project.is_none_or(|project| project.may_be_for(mine.group)))
    }

    /// The name of the group the open chat's project is for, when that is why the
    /// chat cannot be for another of this computer's groups.
    pub fn chat_project_is_for(&self) -> Option<&str> {
        let project = self.chat_project()?;
        let mut kept_out = self.chat_groups.mine().iter();
        if !kept_out.any(|mine| !project.may_be_for(mine.group)) {
            return None;
        }
        let only = self.chat_group_choices().next()?;
        Some(&only.name)
    }

    /// The open chat is set to another group than its project is for, so it uses neither
    /// and nothing of the project.
    pub fn chat_is_kept_from_its_project(&self) -> bool {
        self.chat_for().is_kept_from(self.chat_project())
    }

    /// The choice that `words` after the shortcut name, of those this chat has.
    pub fn chat_group_called(&self, words: &str) -> Option<ChatFor> {
        meant(words, self.chat_group_choices())
    }

    /// Sets the group the open chat is for, or Just me, and keeps what was asked
    /// ready to be asked again when a group was offered for it. `false` when this
    /// chat cannot be for that group; then nothing changed.
    pub fn choose_chat_group(&mut self, group: Option<GroupId>) -> bool {
        if let Some(group) = group
            && !self.chat_group_choices().any(|mine| mine.group == group)
        {
            return false;
        }
        self.sync_active_thread();
        let session = self.session_id.clone();
        if let Some(thread) = self.threads.iter_mut().find(|thread| thread.id == session) {
            thread.chat_for = group.map_or(ChatFor::JustMe, ChatFor::Group);
        }
        match group {
            Some(group) => self.chat_groups.taken(&session, group),
            None => {
                self.chat_groups.withdraw(&session);
            }
        }
        true
    }

    /// What the message at `index` of the open chat can hold of a group, for whatever
    /// the person saves from it.
    pub fn from_group_at(&self, index: usize) -> Option<FromGroup> {
        let message = self.messages.get(index)?;
        // What a task asked and a line of a workflow have a mark of their own.
        if message.role == MessageRole::User || message.from_group().is_some() {
            return message.words_from();
        }
        (self.messages[..index].iter())
            .rfind(|message| message.role == MessageRole::User)?
            .from_group()
    }

    /// The same for something an AI wrote in a chat beside its answers, such as a
    /// message to send: whatever its latest answer for a group can hold.
    pub fn from_group_in(&self, chat: &str) -> Option<FromGroup> {
        (self.messages_in(chat).iter().rev()).find_map(|message| message.from_group())
    }

    /// Every mark in a chat, for whoever gets the whole of it.
    pub fn from_groups_in(&self, chat: &str) -> Vec<FromGroup> {
        marks_in(self.messages_in(chat))
    }

    /// Of a chat that is not here there are none.
    fn messages_in(&self, chat: &str) -> &[ChatMessage] {
        if chat == self.session_id {
            return &self.messages;
        }
        let thread = self.threads.iter().find(|thread| thread.id == chat);
        thread.map_or(&[], |thread| &thread.messages)
    }

    /// What a group has about the latest question in the open chat, while it waits.
    pub fn group_offer(&self) -> Option<&GroupOffer> {
        self.chat_groups.offer(&self.session_id)
    }

    /// What the person is told when the computers of this chat's group were not asked the
    /// latest question.
    pub fn group_not_asked(&self) -> Option<String> {
        self.chat_groups.why_not_asked(&self.session_id)
    }

    /// The person has read it.
    pub fn close_group_not_asked(&mut self) {
        self.chat_groups.withdraw(&self.session_id);
    }

    /// "Not now" on an offer holds for this chat. Once a group was taken there is
    /// nothing left to refuse, only the reminder to ask again to put away.
    pub fn dismiss_group_offer(&mut self) {
        if let Some(offer) = self.chat_groups.withdraw(&self.session_id)
            && !offer.taken
        {
            self.choose_chat_group(None);
        }
    }

    /// The question to ask again now that the chat uses a group. `None` while a
    /// reply is still being written, so that it is never asked twice by mistake.
    pub fn question_to_ask_again(&self) -> Option<String> {
        let offer = self.group_offer().filter(|offer| offer.taken)?;
        if self.is_generating {
            return None;
        }
        self.messages
            .iter()
            .find(|message| message.id == offer.message)
            .map(|message| message.text.clone())
    }

    /// The bounded conversation that goes with the latest message of the open chat.
    pub fn turn_context(&self) -> ConversationContext {
        let chat_for = self.chat_for();
        let from_phone = (self.messages.iter())
            .rfind(|message| message.role == MessageRole::User)
            .is_some_and(|message| message.from_phone);
        ConversationContext::before_current_turn(&self.messages)
            .in_project(self.chat_project())
            .beside_workflow(self.open_workflow())
            .for_chat(chat_for)
            .from_where_it_is_not_seen(from_phone)
    }

    pub(super) fn fold_chat_group(&mut self, event: &ChatGroupEvent) {
        let last =
            |state: &Self| (state.messages.iter()).rposition(|one| one.role == MessageRole::User);
        let asked = |state: &Self, message: &Option<String>| match message {
            Some(id) => state.messages.iter().position(|one| &one.id == id),
            None => last(state),
        };
        match event {
            ChatGroupEvent::Using { message, from, .. } => {
                if let Some(at) = asked(self, message)
                    && self.messages[at].from_group() != Some(*from)
                {
                    self.messages[at].mark_from(*from);
                    self.sync_active_thread();
                }
            }
            ChatGroupEvent::Found {
                message, groups, ..
            } => {
                let latest = last(self);
                let Some(at) = asked(self, message).filter(|at| Some(*at) == latest) else {
                    return;
                };
                if !self.chat_for().is_unchosen() || self.chat_group().is_some() {
                    return;
                }
                let project = self.chat_project();
                let groups: Vec<GroupId> = groups
                    .iter()
                    .copied()
                    .filter(|group| project.is_none_or(|project| project.may_be_for(*group)))
                    .collect();
                let (session, question) = (self.session_id.clone(), self.messages[at].id.clone());
                self.chat_groups.found(&session, question, &groups);
            }
            ChatGroupEvent::NotAsked { message, group, .. } => {
                let latest = last(self);
                if latest.is_some() && asked(self, message) == latest {
                    self.chat_groups.note_not_asked(&self.session_id, *group);
                }
            }
        }
    }

    /// Remembers that the message about to be sent or queued came from a phone,
    /// where the group this chat is for cannot be seen.
    pub fn sending_from_phone(&mut self, from_phone: bool) {
        self.phone_sends = from_phone;
    }

    pub(super) fn queue_prompt(&mut self, prompt: &str) {
        self.queued_prompts.push(prompt.to_owned());
        if self.phone_sends {
            self.queued_from_phone
                .insert((self.session_id.clone(), prompt.to_owned()));
        }
    }

    /// Whether the message that begins a turn came from a phone. The same words
    /// queued at the computer too count as the phone's.
    pub(super) fn turn_is_from_phone(&mut self, prompt: &str) -> bool {
        let queued = (self.queued_from_phone).remove(&(self.session_id.clone(), prompt.to_owned()));
        queued || self.phone_sends
    }
}
