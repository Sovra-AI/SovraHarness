//! Live transcripts move between the visible pane and their owning conversations.
//! Swapping buffers avoids copying a growing transcript on every streamed chunk.

use std::collections::BTreeMap;

use super::{ChatMessage, ChatThread, Event, WorkspaceState};
use crate::{Command, Speaker};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct ConversationRun {
    messages: Vec<ChatMessage>,
    queued: Vec<String>,
    generating: bool,
    reconnecting: bool,
    tries_unanswered: u32,
    room: crate::teams::TeamRoom,
    speakers: BTreeMap<String, Speaker>,
    awaiting_setup: Option<(String, String)>,
}

impl ConversationRun {
    fn swap(&mut self, workspace: &mut WorkspaceState) {
        std::mem::swap(&mut self.messages, &mut workspace.messages);
        std::mem::swap(&mut self.queued, &mut workspace.queued_prompts);
        std::mem::swap(&mut self.generating, &mut workspace.is_generating);
        std::mem::swap(&mut self.reconnecting, &mut workspace.is_reconnecting);
        std::mem::swap(&mut self.tries_unanswered, &mut workspace.tries_unanswered);
        std::mem::swap(&mut self.room, &mut workspace.room);
        std::mem::swap(&mut self.speakers, &mut workspace.team_subagents);
        std::mem::swap(
            &mut self.awaiting_setup,
            &mut workspace.prompt_awaiting_setup,
        );
    }

    fn retain(&mut self) -> bool {
        if !self.generating {
            // Completed wording already belongs to the saved history snapshot.
            self.messages.clear();
            self.speakers.clear();
        }
        self.generating || !self.queued.is_empty() || self.awaiting_setup.is_some()
    }
}

impl WorkspaceState {
    pub(super) fn link_memory_source(
        &mut self,
        saved: &crate::MemorySourceMessage,
        source: &crate::EpisodeId,
    ) {
        if saved.id.is_none()
            && (saved.role == crate::MessageRole::User || saved.in_reply_to.is_none())
        {
            return;
        }
        let matched = self
            .messages
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, message)| {
                (message.role == saved.role
                    && message.text == saved.text
                    && saved.id.as_ref().is_none_or(|id| id == &message.id)
                    && saved.in_reply_to.as_ref().is_none_or(|id| {
                        self.messages[..index]
                            .iter()
                            .rev()
                            .find(|message| message.role == crate::MessageRole::User)
                            .is_some_and(|message| &message.id == id)
                    }))
                .then_some(index)
            });
        if let Some(index) = matched {
            self.messages[index]
                .source
                .get_or_insert_with(|| source.clone());
            // Admission metadata does not make an older conversation newly active.
            if let Some(thread) = self
                .threads
                .iter_mut()
                .find(|thread| thread.id == self.session_id)
            {
                thread.messages.clone_from(&self.messages);
            }
        }
    }
    pub(super) fn park_conversation(&mut self) {
        let mut run = ConversationRun::default();
        run.swap(self);
        if run.retain() {
            self.background_conversations
                .insert(self.session_id.clone(), run);
        }
    }

    pub(super) fn focus_conversation(&mut self, thread: &ChatThread) {
        let parked = self.background_conversations.contains_key(&thread.id);
        let mut run = self
            .background_conversations
            .remove(&thread.id)
            .unwrap_or_default();
        if run.messages.is_empty() {
            run.messages.clone_from(&thread.messages);
        }
        // A parked run already holds the room for a turn that is still going.
        if !parked {
            run.room.clone_from(&thread.room);
        }
        run.swap(self);
        self.session_id.clone_from(&thread.id);
    }

    /// Ends every reply that still goes, as **Stop** does, and says whose they were. What
    /// there is of each is in its thread then, to be saved, and what is still on its way
    /// is not taken in.
    pub fn interrupt_every_reply(&mut self) -> Vec<String> {
        let mut replying: Vec<String> = self
            .background_conversations
            .iter()
            .filter(|(_, run)| run.generating)
            .map(|(session, _)| session.clone())
            .collect();
        if self.is_generating {
            replying.push(self.session_id.clone());
        }
        for session in &replying {
            self.in_conversation(session, Self::interrupt_generation);
        }
        replying
    }

    /// Fold into the event's existing, non-deleted conversation, keeping the
    /// selected pane unchanged. Unknown sessions never create phantom chats.
    pub fn apply_event(&mut self, event: &Event) -> Option<Command> {
        // Locking cleared the chats. The late words of a reply would begin the open one
        // anew, without its question, and that would be saved over the whole one.
        if self.vault.locked && event.session_id().is_some() {
            return None;
        }
        let fold = |state: &mut Self| {
            state
                .fold_event(event)
                .map(|prompt| state.prompt_command(&prompt))
        };
        match event.session_id() {
            Some(session) if session != self.session_id => {
                self.in_conversation(session, fold).flatten()
            }
            Some(_) | None => fold(self),
        }
    }

    /// Does `act` in the conversation `session`, whether or not it is the one
    /// on screen, and leaves the selected pane as it is. `None`, with nothing
    /// done, for a conversation that is not there or was deleted.
    pub(super) fn in_conversation<T>(
        &mut self,
        session: &str,
        act: impl FnOnce(&mut Self) -> T,
    ) -> Option<T> {
        if session == self.session_id {
            return Some(act(self));
        }
        let thread = self
            .threads
            .iter()
            .find(|thread| thread.id == session && thread.is_active())?;
        let parked = self.background_conversations.contains_key(session);
        let mut run = self
            .background_conversations
            .remove(session)
            .unwrap_or_default();
        if run.messages.is_empty() {
            run.messages.clone_from(&thread.messages);
        }
        if !parked {
            run.room.clone_from(&thread.room);
        }
        let visible = std::mem::replace(&mut self.session_id, session.to_owned());
        run.swap(self);
        let done = act(self);
        run.swap(self);
        self.session_id = visible;
        if run.retain() {
            self.background_conversations
                .insert(session.to_owned(), run);
        }
        Some(done)
    }

    pub fn is_local_project_request(&self, prompt: &str) -> bool {
        self.chat_project()
            .is_some_and(|p| p.request(prompt).is_some())
    }

    /// The composer checks the arguments of /team before it opens another
    /// chat so a document question keeps the current project's scope.
    pub fn is_project_document_request(&self, prompt: &str) -> bool {
        self.chat_project().is_some() && Self::document_prompt(prompt)
    }

    pub(super) fn document_prompt(prompt: &str) -> bool {
        crate::projects::documents_only(prompt)
            || prompt.split_whitespace().next().is_some_and(|word| {
                ["/search-files", "/find-files", "/file-search"]
                    .iter()
                    .any(|alias| word.eq_ignore_ascii_case(alias))
            })
    }

    /// Whether a message in the open chat can be about the workflow beside it. Not
    /// while a plan waits here, is still to come or is being built: what is written then
    /// is for the plan. Nor in a chat with a team, whose helpers have no such tools.
    pub fn can_be_about_a_workflow(&self) -> bool {
        !self.workflow_plans.open_in(&self.session_id)
            && !self.room.is_team_chat()
            && crate::workflow_builder::still_planning(&self.messages).is_none()
    }

    /// The workflow the latest message is about: the one beside the open chat, with the
    /// mark for it on. A message that brought files is about the files.
    fn open_workflow(&self) -> Option<&crate::workflows::WorkflowId> {
        let brought_files = self
            .messages
            .iter()
            .rfind(|message| message.role == crate::MessageRole::User)
            .is_some_and(|message| !message.attachments.is_empty());
        self.marked_workflow().filter(|_| !brought_files)
    }

    /// The workflow beside the open chat, with the mark for it on.
    pub(super) fn marked_workflow(&self) -> Option<&crate::workflows::WorkflowId> {
        self.workflow_beside
            .as_ref()
            .filter(|(chat, _)| *chat == self.session_id)
            .filter(|_| !self.workflow_plans.open_in(&self.session_id))
            .map(|(_, workflow)| workflow)
    }

    /// The command carries its conversation and bounded context, so navigation
    /// between reduction and dispatch cannot redirect a queued follow-up.
    pub fn prompt_command(&self, prompt: &str) -> Command {
        let team = self.team_prompt(prompt);
        let prompt = team.unwrap_or(prompt);
        // A request for just the project's documents uses the scoped reader
        // for this turn even if a team or an earlier attachment is present.
        let linked = self.is_project_document_request(prompt);
        let context = crate::ConversationContext::before_current_turn(&self.messages)
            .in_project(self.chat_project())
            .beside_workflow(self.open_workflow());
        if team.is_some() && !linked && !self.is_local_project_request(prompt) {
            return Command::Teams(crate::teams::TeamCommand::Run {
                session_id: self.session_id.clone(),
                prompt: prompt.to_owned(),
                context,
                room: self.room.clone(),
            });
        }
        let context = Some(context);
        if !linked
            && !self.is_local_project_request(prompt)
            && let Some(message) = self
                .messages
                .iter()
                .rev()
                .find(|message| !message.attachments.is_empty())
        {
            Command::RunWithFiles {
                session_id: self.session_id.clone(),
                prompt: prompt.to_owned(),
                context,
                attachment_ids: message
                    .attachments
                    .iter()
                    .map(|file| file.id.clone())
                    .collect(),
            }
        } else {
            Command::RunPrompt {
                session_id: self.session_id.clone(),
                prompt: prompt.to_owned(),
                context,
            }
        }
    }

    /// Setup completed while this conversation was elsewhere; keep its original request.
    pub fn resume_ready_prompt(&mut self) -> Option<Command> {
        self.take_prompt_awaiting_setup()
            .map(|prompt| self.prompt_command(&prompt))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgUiEvent, Timestamp};

    #[test]
    fn previewing_a_project_never_creates_history_or_reuses_a_main_chat() {
        let mut state = WorkspaceState::new(1);
        let main = state.session_id.clone();
        state
            .projects
            .book
            .create("one", "One", Timestamp(1))
            .unwrap();
        state
            .projects
            .book
            .create("two", "Two", Timestamp(2))
            .unwrap();
        assert!(!state.visit_project_chat("missing"));
        assert!(state.visit_project_chat("one"));
        let first = state.session_id.clone();
        assert_ne!(first, main);
        assert_eq!(state.chat_project().unwrap().id, "one");
        assert!(state.projects.book.of_chat(&first).is_none());
        assert!(state.visit_project_chat("two"));
        assert_ne!(first, state.session_id);
        assert_eq!(state.start_new_chat().id, main);
        assert!(state.visit_project_chat("one"));
        assert_eq!(state.session_id, first);
        assert_eq!(state.start_project_chat("one").unwrap().id, first);
        assert_eq!(state.projects.book.of_chat(&first).unwrap().id, "one");
        state.record_project_request("Add note: delivery");
        assert!(state.visit_project_chat("two"));
        assert!(state.visit_project_chat("one"));
        assert_eq!(state.session_id, first);
        assert_eq!(state.messages[0].text, "Add note: delivery");
    }

    #[test]
    fn a_project_lookup_keeps_its_question_as_the_title_even_in_the_background() {
        for question in [
            "What files are in this project?",
            "Ask files: What is due?",
            "/team /search-files What is due?",
        ] {
            let mut state = WorkspaceState::new(1);
            let session_id = state.session_id.clone();
            state
                .projects
                .book
                .create("test", "Test", Timestamp(1))
                .unwrap();
            state
                .projects
                .book
                .add_chat("test", &session_id, Timestamp(2))
                .unwrap();
            state.submit_prompt(question);
            state.apply_event(&Event::AgentChunk {
                session_id: session_id.clone(),
                text: "No evidence.".into(),
            });
            state.apply_event(&Event::AgentCompleted {
                session_id: session_id.clone(),
            });
            state.start_new_chat();
            let thread = state.threads.iter().find(|t| t.id == session_id).unwrap();
            assert_eq!(
                thread.title,
                crate::chat_history::derive_chat_title(question)
            );
            assert!(thread.messages.len() >= 2);
            assert!(state.take_pending_title_request(&session_id).is_none());
        }
    }

    #[test]
    fn project_document_questions_use_the_scoped_reader_even_in_a_team_chat() {
        let mut state = WorkspaceState::new(1);
        let room = crate::teams::TeamRoom::direct("sam");
        state.set_room(room.clone());
        let ask_team = |state: &WorkspaceState, prompt: &str| {
            assert!(matches!(state.prompt_command(prompt), Command::Teams(_)));
        };
        ask_team(&state, "Ask files: When is it due?");
        state
            .projects
            .book
            .create("test", "Test", Timestamp(1))
            .unwrap();
        state
            .projects
            .book
            .add_chat("test", &state.session_id, Timestamp(2))
            .unwrap();
        for prompt in [
            "Ask files: When is it due?",
            "/search-files When is it due?",
            "/find-files When is it due?",
            "/FILE-SEARCH\tWhen is it due?",
            "When is it due according to the linked documents?",
            "Add note Budget: Keep the receipt",
            "Project commands",
            "Show board",
            "/team Ask files: When is it due?",
        ] {
            let Command::RunPrompt {
                session_id,
                prompt: sent,
                context: Some(context),
            } = state.prompt_command(prompt)
            else {
                panic!("expected a scoped document lookup for {prompt}");
            };
            assert_eq!(session_id, state.session_id);
            assert_eq!(sent, prompt.trim_start_matches("/team "));
            assert_eq!(context.expected_project(), Some("test"));
        }
        assert_eq!(state.room, room);
        ask_team(&state, "What do you think?");
    }

    #[test]
    fn reconnecting_only_follows_the_running_turn_and_never_enters_history() {
        let mut state = WorkspaceState::new(1);
        state.submit_prompt("First");
        let first = state.session_id.clone();
        let retry = Event::AgentReconnecting {
            session_id: first.clone(),
        };
        state.apply_event(&retry);
        assert!(!state.is_reconnecting);
        state.apply_event(&Event::AgentThinkingChunk {
            session_id: first.clone(),
            text: "Checking".into(),
            elapsed_ms: 10,
        });
        state.start_new_chat();
        state.submit_prompt("Second");
        let saved = state.threads.clone();
        state.apply_event(&retry);
        assert!(!state.is_reconnecting);
        assert_eq!(state.threads, saved);
        assert!(state.select_thread(&first));
        assert!(state.is_reconnecting);
        assert_eq!(state.messages.len(), 2);
        state.apply_event(&Event::AgentChunk {
            session_id: first.clone(),
            text: "Progress".into(),
        });
        assert!(!state.is_reconnecting);
        state.apply_event(&retry);
        state.interrupt_generation();
        assert!(!state.is_reconnecting);
        state.apply_event(&retry);
        assert!(
            !state.is_reconnecting,
            "a late notice after Stop does nothing"
        );
        state.submit_prompt("Next");
        state.apply_event(&retry);
        assert!(
            !state.is_reconnecting,
            "progress from earlier turns does not count"
        );
        state.apply_event(&Event::AgentCompleted { session_id: first });
        assert!(!state.is_reconnecting);
    }

    #[test]
    fn words_after_a_step_start_a_new_paragraph() {
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let session = state.session_id.clone();
        state.submit_prompt("Fix the board");
        let say = |state: &mut WorkspaceState, text: &str| {
            state.apply_event(&Event::AgentChunk {
                session_id: session.clone(),
                text: text.into(),
            });
        };
        say(&mut state, "I will fix ");
        say(&mut state, "it.");
        let snapshot = |steps: usize| Event::AgUi {
            session_id: session.clone(),
            event: AgUiEvent::ActivitySnapshot {
                message_id: "work".into(),
                activity: crate::agui::LiveActivity::Work(crate::work::WorkActivity {
                    hidden_steps: u32::try_from(steps).unwrap(),
                    ..Default::default()
                }),
            },
        };
        state.apply_event(&snapshot(0));
        say(&mut state, " Still.");
        state.apply_event(&snapshot(1));
        say(&mut state, "Let me check.");
        say(&mut state, " Done.");
        assert_eq!(
            state.messages.last().unwrap().text,
            "I will fix it. Still.\n\nLet me check. Done."
        );
    }

    #[test]
    fn durable_reply_receipt_links_the_exact_visible_message_to_its_source() {
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let session = state.session_id.clone();
        state.submit_prompt("Give a fixture greeting");
        state.apply_event(&Event::AgentChunk {
            session_id: session.clone(),
            text: "Hello fixture".into(),
        });
        state.apply_event(&Event::Memory(crate::MemoryEvent::SourceSaved {
            session_id: session,
            message: Some(crate::MemorySourceMessage {
                id: None,
                in_reply_to: Some(state.messages[0].id.clone()),
                role: crate::MessageRole::Assistant,
                text: "Hello fixture".into(),
            }),
            receipt: crate::MemorySourceReceipt {
                source_id: crate::EpisodeId("episode:reply".into()),
                version: 1,
                has_processing_job: false,
            },
        }));
        let saved = serde_json::to_value(state.messages.last().unwrap()).unwrap();
        assert_eq!(
            saved.get("source"),
            Some(&serde_json::json!("episode:reply"))
        );
    }

    #[test]
    fn late_receipts_use_exact_turn_identity_without_overwriting_or_reordering_chats() {
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let session = state.session_id.clone();
        state.submit_prompt("First question");
        let user = state.messages[0].id.clone();
        state.apply_event(&Event::AgentChunk {
            session_id: session.clone(),
            text: "Same answer".into(),
        });
        state.apply_event(&Event::AgentCompleted {
            session_id: session.clone(),
        });
        let before = state
            .threads
            .iter()
            .find(|thread| thread.id == session)
            .unwrap()
            .updated_at;
        state.start_new_chat();
        state.submit_prompt("Other question");
        let selected = state.session_id.clone();
        for (parent, text, source) in [
            ("wrong", "Same answer", "episode:wrong-turn"),
            (user.as_str(), "Changed answer", "episode:wrong-text"),
            (user.as_str(), "Same answer", "episode:correct"),
            (user.as_str(), "Same answer", "episode:replacement"),
        ] {
            state.apply_event(&Event::Memory(crate::MemoryEvent::SourceSaved {
                session_id: session.clone(),
                message: Some(crate::MemorySourceMessage {
                    id: None,
                    in_reply_to: Some(parent.into()),
                    role: crate::MessageRole::Assistant,
                    text: text.into(),
                }),
                receipt: crate::MemorySourceReceipt {
                    source_id: crate::EpisodeId(source.into()),
                    version: 1,
                    has_processing_job: false,
                },
            }));
        }
        assert_eq!(state.session_id, selected);
        assert!(
            state
                .messages
                .iter()
                .all(|message| message.source.is_none())
        );
        let thread = state
            .threads
            .iter()
            .find(|thread| thread.id == session)
            .unwrap();
        assert_eq!(thread.updated_at, before);
        assert_eq!(
            thread.messages.last().unwrap().source,
            Some(crate::EpisodeId("episode:correct".into()))
        );
    }

    /// Regression: a task that fired while another chat was on screen left an
    /// empty reply in its own chat, because nothing kept its live text.
    #[test]
    fn a_task_that_fires_behind_another_chat_keeps_its_question_and_reply() {
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let visible = state.session_id.clone();
        let item = state
            .create_schedule("Morning news", "every day at 9", "Summarise the news")
            .expect("a plain daily task is accepted");
        let session = format!("{}-at-200", item.id);
        let model = crate::ResponseModel {
            route: None,
            model_id: "fixture".into(),
            name: "Fixture".into(),
            provider: String::new(),
        };
        state.apply_event(&Event::Schedule(crate::ScheduleEvent::Fired {
            schedule_id: item.id.clone(),
            session_id: session.clone(),
            name: item.name,
        }));
        state.apply_event(&Event::AgentResponseStarted {
            session_id: session.clone(),
            model,
        });
        for text in ["Good ", "morning."] {
            state.apply_event(&Event::AgentChunk {
                session_id: session.clone(),
                text: text.into(),
            });
        }
        let next = state.apply_event(&Event::AgentCompleted {
            session_id: session.clone(),
        });
        assert_eq!(next, None);
        assert_eq!(state.session_id, visible);
        assert!(state.messages.is_empty(), "the open chat is untouched");
        assert!(!state.is_generating);
        let thread = state
            .threads
            .iter()
            .find(|thread| thread.id == session)
            .unwrap();
        assert_eq!(thread.title, "Morning news");
        assert_eq!(thread.messages.len(), 2);
        assert_eq!(thread.messages[0].role, crate::MessageRole::User);
        assert_eq!(
            thread.messages[0].text,
            "[Schedule: Morning news] Summarise the news"
        );
        assert_eq!(thread.messages[1].text, "Good morning.");
        assert_eq!(thread.last_message_preview, "Good morning.");
        assert!(
            !state.background_conversations.contains_key(&session),
            "a finished run is not kept"
        );
        assert!(state.select_thread(&session));
        assert!(!state.is_generating);
        assert_eq!(state.messages.last().unwrap().text, "Good morning.");
    }

    /// A message task sends its text and has no reply, so its chat gets no question.
    #[test]
    fn a_message_task_that_fires_adds_no_question_to_its_chat() {
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let mut item = state
            .create_schedule("Wake Ryan", "every day at 9", "Send Ryan a message")
            .expect("a plain daily task is accepted");
        item.send = Some(crate::ScheduledSend {
            channel: crate::ChannelKind::WhatsApp,
            recipient: "+44 7000 000000".into(),
            text: "wake up".into(),
            alternatives: Vec::new(),
            stop_after_last: false,
        });
        state.schedules = vec![item.clone()];
        for schedule_id in [item.id.as_str(), "sched-unknown"] {
            let session = format!("{schedule_id}-at-200");
            state.apply_event(&Event::Schedule(crate::ScheduleEvent::Fired {
                schedule_id: schedule_id.into(),
                session_id: session.clone(),
                name: "Wake Ryan".into(),
            }));
            let thread = state
                .threads
                .iter()
                .find(|thread| thread.id == session)
                .unwrap();
            assert_eq!(thread.messages, []);
        }
    }

    fn team_event(state: &mut WorkspaceState, session: &str, event: AgUiEvent) {
        state.apply_event(&Event::AgUi {
            session_id: session.into(),
            event,
        });
    }

    #[test]
    fn concurrent_team_runs_keep_speakers_and_completion_in_their_own_conversations() {
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let first = state.session_id.clone();
        state.submit_prompt("@priya First question");
        team_event(
            &mut state,
            &first,
            AgUiEvent::RunStarted { run_id: "a".into() },
        );
        team_event(
            &mut state,
            &first,
            AgUiEvent::SubagentStarted {
                subagent_run_id: "a-member".into(),
                name: "priya".into(),
                description: "helper".into(),
                speaker: Speaker {
                    member_id: "priya".into(),
                    name: "Priya".into(),
                    icon: String::new(),
                    role: "Researcher".into(),
                },
            },
        );
        let second = state.start_new_chat().id;
        state.submit_prompt("Second question");
        team_event(
            &mut state,
            &second,
            AgUiEvent::RunStarted { run_id: "b".into() },
        );
        team_event(
            &mut state,
            &second,
            AgUiEvent::SubagentStarted {
                subagent_run_id: "b-member".into(),
                name: "kai".into(),
                description: "helper".into(),
                speaker: Speaker {
                    member_id: "kai".into(),
                    name: "Kai".into(),
                    icon: String::new(),
                    role: "Helper".into(),
                },
            },
        );
        team_event(
            &mut state,
            &first,
            AgUiEvent::TextMessageStart {
                message_id: "a-reply".into(),
                subagent_run_id: Some("a-member".into()),
            },
        );
        team_event(
            &mut state,
            &first,
            AgUiEvent::TextMessageContent {
                message_id: "a-reply".into(),
                delta: "First answer, 茶.".into(),
            },
        );
        team_event(
            &mut state,
            &first,
            AgUiEvent::TextMessageEnd {
                message_id: "a-reply".into(),
            },
        );
        team_event(
            &mut state,
            &first,
            AgUiEvent::RunFinished { run_id: "a".into() },
        );
        assert_eq!(state.session_id, second);
        assert_eq!(state.messages.len(), 1);
        assert!(state.is_generating);
        team_event(
            &mut state,
            &second,
            AgUiEvent::TextMessageStart {
                message_id: "b-reply".into(),
                subagent_run_id: Some("b-member".into()),
            },
        );
        team_event(
            &mut state,
            &second,
            AgUiEvent::TextMessageContent {
                message_id: "b-reply".into(),
                delta: "Second answer".into(),
            },
        );
        assert_eq!(state.messages.last().unwrap().author, "Kai");
        assert!(state.select_thread(&first));
        assert!(!state.is_generating);
        let reply = state.messages.last().unwrap();
        assert_eq!(reply.text, "First answer, 茶.");
        assert_eq!(reply.author, "Priya");
        assert_eq!(reply.speaker.as_ref().unwrap().member_id, "priya");
        state.apply_event(&Event::AgentError {
            session_id: second.clone(),
            message: "Second request failed".into(),
        });
        assert!(state.select_thread(&second));
        assert!(!state.is_generating);
        assert!(
            state
                .messages
                .last()
                .unwrap()
                .text
                .contains("Second request failed")
        );
    }

    #[test]
    fn deleting_background_work_discards_its_queue_and_late_events_cannot_revive_it() {
        let mut state = WorkspaceState::new(1);
        let first = state.session_id.clone();
        state.submit_prompt("First");
        state.submit_prompt("Queued");
        let second = state.start_new_chat().id;
        state.submit_prompt("Second");
        assert!(state.delete_thread(&first));
        let deleted = state
            .threads
            .iter()
            .find(|thread| thread.id == first)
            .unwrap()
            .clone();
        for event in [
            Event::AgentChunk {
                session_id: first.clone(),
                text: "late text".into(),
            },
            Event::AgentCompleted {
                session_id: first.clone(),
            },
        ] {
            assert!(state.apply_event(&event).is_none());
        }
        assert_eq!(
            state.threads.iter().find(|thread| thread.id == first),
            Some(&deleted)
        );
        assert_eq!(state.session_id, second);
        assert!(state.is_generating);
        assert!(!state.select_thread(&first));
    }

    #[test]
    fn returning_after_setup_keeps_the_original_unsent_request() {
        let mut state = WorkspaceState::new(1);
        let first = state.session_id.clone();
        state.models_loaded = true;
        state.has_active_llm = false;
        assert!(state.submit_prompt("The original request").is_none());
        state.start_new_chat();
        state.has_active_llm = true;
        assert!(state.resume_ready_prompt().is_none());
        assert!(state.select_thread(&first));
        assert!(
            matches!(state.resume_ready_prompt(), Some(Command::RunPrompt { session_id, prompt, .. }) if session_id == first && prompt == "The original request")
        );
        assert!(state.resume_ready_prompt().is_none());
        assert!(state.is_generating);
        assert_eq!(state.messages.len(), 1);
    }

    fn plan_card(plan: &str) -> crate::AgUiWidget {
        use crate::workflow_builder::{Plan, PlanCard, PlanId};
        let lines = ["Look", "Count", "Tell you"].map(str::to_owned);
        let plan_text = Plan::checked(&lines, &["PDF files".to_owned()]).unwrap();
        crate::AgUiWidget::WorkflowPlan(PlanCard::new(PlanId::new(plan), plan_text))
    }

    fn plan_told(
        session: &str,
        plan: &str,
        standing: crate::workflow_builder::PlanStanding,
    ) -> Event {
        let approved = standing == crate::workflow_builder::PlanStanding::Approved;
        Event::WorkflowPlan(crate::workflow_builder::PlanEvent {
            session_id: session.to_owned(),
            plan: crate::workflow_builder::PlanId::new(plan),
            standing,
            assumptions: approved.then(|| vec!["Any files".to_owned()]),
        })
    }

    fn shows_plan(state: &mut WorkspaceState, session: &str, plan: &str) {
        use crate::workflow_builder::PlanStanding;
        for event in [
            plan_told(session, plan, PlanStanding::Waiting),
            Event::AgUiSurface {
                session_id: session.to_owned(),
                widget: plan_card(plan),
            },
            Event::AgentCompleted {
                session_id: session.to_owned(),
            },
        ] {
            assert_eq!(state.apply_event(&event), None);
        }
    }

    fn saved_cards(
        state: &WorkspaceState,
        session: &str,
    ) -> Vec<crate::workflow_builder::PlanCard> {
        state
            .threads
            .iter()
            .filter(|thread| thread.id == session)
            .flat_map(|thread| &thread.messages)
            .flat_map(|message| &message.widgets)
            .filter_map(|widget| match widget {
                crate::AgUiWidget::WorkflowPlan(card) => Some(card.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_approved_plan_sends_the_helper_on_in_its_own_chat_even_behind_another() {
        use crate::workflow_builder::{BUILD_IT, PlanStanding};
        let mut state = WorkspaceState::new(1);
        let first = state.session_id.clone();
        state.submit_prompt("/workflows count my invoices").unwrap();
        shows_plan(&mut state, &first, "a");
        assert!(state.talks_about_a_workflow());
        // The person has gone to another chat when the approval is told.
        let _ = state.start_new_chat();
        let second = state.session_id.clone();
        assert!(!state.talks_about_a_workflow());
        let sent = state.apply_event(&plan_told(&first, "a", PlanStanding::Approved));
        let Some(Command::RunPrompt {
            session_id, prompt, ..
        }) = sent
        else {
            panic!("the helper is sent on: {sent:?}");
        };
        assert_eq!((session_id.as_str(), prompt.as_str()), (&*first, BUILD_IT));
        assert_eq!(state.session_id, second, "nobody was moved");
        // The saved card holds what was approved, as the person left it.
        let cards = saved_cards(&state, &first);
        assert_eq!(cards[0].standing, PlanStanding::Approved);
        assert_eq!(cards[0].assumptions, ["Any files"]);
        // Told again, nothing is sent a second time.
        assert_eq!(
            state.apply_event(&plan_told(&first, "a", PlanStanding::Approved)),
            None
        );
    }

    /// Only the button on the card starts a plan. An AI on this computer took
    /// five minutes over "yes, build it" and made another plan of it.
    #[test]
    fn a_plain_yes_to_a_plan_is_answered_by_sovra_and_starts_nothing() {
        use crate::workflow_builder::{PRESS_BUILD_IT, PlanStanding};
        let mut state = WorkspaceState::new(1);
        let session = state.session_id.clone();
        let last = |state: &WorkspaceState| {
            let lines = &state.messages[state.messages.len() - 2..];
            [lines[0].text.clone(), lines[1].text.clone()]
        };
        // Without a plan it is a message like any other.
        assert!(state.submit_prompt("yes").is_some());
        assert_eq!(state.submit_prompt("ok do it"), None);
        // One that waited behind the reply with the plan is answered then.
        shows_plan(&mut state, &session, "a");
        assert_eq!(last(&state), ["ok do it", PRESS_BUILD_IT]);
        assert!(!state.is_generating && state.queued_prompts.is_empty());

        assert_eq!(state.submit_prompt("Yes, build it"), None);
        assert_eq!(last(&state), ["Yes, build it", PRESS_BUILD_IT]);
        assert!(!state.is_generating && state.points_at_the_plan());
        assert_eq!(state.last_message_waits(), None);
        assert_eq!(
            state
                .workflow_plans
                .standing(&crate::workflow_builder::PlanId::new("a")),
            Some(&PlanStanding::Waiting),
            "nothing was approved"
        );
        // It is kept with the chat, as a line of the helper's.
        let saved = &state
            .threads
            .iter()
            .find(|one| one.id == session)
            .unwrap()
            .messages;
        assert_eq!(saved.last().unwrap().text, PRESS_BUILD_IT);

        // Anything more than a yes goes to the helper.
        assert!(state.submit_prompt("yes, but only PDF files").is_some());
        state.apply_event(&Event::AgentCompleted {
            session_id: session.clone(),
        });
        // So does a yes when there is no plan to press a button on.
        state.apply_event(&plan_told(&session, "a", PlanStanding::Declined));
        assert!(state.submit_prompt("yes").is_some());
    }

    #[test]
    fn what_is_written_beside_a_workflow_says_which_one_is_open() {
        use crate::workflow_builder::PlanStanding;
        let mut state = WorkspaceState::new(1);
        let session = state.session_id.clone();
        let open = |state: &WorkspaceState| match state.prompt_command("add a step") {
            Command::RunPrompt { context, .. } | Command::RunWithFiles { context, .. } => {
                context.unwrap().open_workflow().cloned()
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(open(&state), None);
        let workflow = crate::workflows::WorkflowId::from("art-1");
        state.workflow_beside = Some((session, workflow.clone()));
        assert_eq!(open(&state), Some(workflow));
        assert!(state.talks_about_a_workflow(), "it is no program to write");
        // A message that brings files is about the files, and the next one is not.
        let file = crate::files::Attachment {
            id: "a-file".into(),
            name: "list.txt".into(),
            mime_type: "text/plain".into(),
            size_bytes: 3,
            purpose: crate::files::ModelPurpose::Documents,
            sections: 1,
            note: None,
            thumbnail: Vec::new(),
        };
        assert!(state.submit_file_prompt("What is this?", vec![file]));
        assert_eq!(open(&state), None);
        state.is_generating = false;
        assert!(state.submit_prompt("Add a step").is_some());
        assert!(open(&state).is_some());
        // While a plan waits here, what is written is for the plan.
        assert!(state.can_be_about_a_workflow());
        let here = state.session_id.clone();
        state.apply_event(&plan_told(&here, "a", PlanStanding::Waiting));
        assert!(!state.can_be_about_a_workflow());
        assert_eq!(open(&state), None);
        state.apply_event(&plan_told(&here, "a", PlanStanding::Declined));
        assert!(open(&state).is_some());
        // Another chat has nothing beside it.
        let _ = state.start_new_chat();
        assert_eq!(open(&state), None);
    }

    /// The answer to "Which folder?" can sound like a program to write, and the
    /// message that carries it says what the chat is still to have.
    #[test]
    fn a_chat_is_about_a_workflow_from_the_message_that_asks_for_one_to_its_plan() {
        use crate::workflow_builder::PlanAsk;
        let mut state = WorkspaceState::new(1);
        let session = state.session_id.clone();
        let asks = |state: &WorkspaceState, prompt: &str| match state.prompt_command(prompt) {
            Command::RunPrompt { context, .. } => context.unwrap().open_ask().map(|open| open.ask),
            other => panic!("{other:?}"),
        };
        assert!(!state.talks_about_a_workflow());
        let prompt = state.submit_prompt("/workflows count my invoices").unwrap();
        assert_eq!(asks(&state, &prompt), None, "it asks by itself");
        for event in [
            Event::AgentChunk {
                session_id: session.clone(),
                text: "What is it to make?".into(),
            },
            Event::AgentCompleted {
                session_id: session.clone(),
            },
        ] {
            assert_eq!(state.apply_event(&event), None);
        }
        assert!(state.talks_about_a_workflow());
        let prompt = state.submit_prompt("build a website in HTML").unwrap();
        assert_eq!(asks(&state, &prompt), Some(PlanAsk::New));
        shows_plan(&mut state, &session, "a");
        let prompt = state.submit_prompt("Thank you").unwrap();
        assert_eq!(asks(&state, &prompt), None);
    }

    #[test]
    fn an_approval_waits_behind_a_reply_and_goes_to_sovra_in_a_chat_with_helpers() {
        use crate::workflow_builder::{BUILD_IT, PlanStanding};
        let mut state = WorkspaceState::new(1);
        let session = state.session_id.clone();
        shows_plan(&mut state, &session, "a");
        state.submit_prompt("What is the weather?").unwrap();
        state.set_room(crate::teams::TeamRoom::group(["priya"]));
        // Pressed while the helper is still writing: it is sent after that.
        assert_eq!(
            state.apply_event(&plan_told(&session, "a", PlanStanding::Approved)),
            None
        );
        assert_eq!(state.queued_prompts, [BUILD_IT]);
        let next = state.apply_event(&Event::AgentCompleted {
            session_id: session.clone(),
        });
        assert!(
            matches!(&next, Some(Command::RunPrompt { prompt, .. }) if prompt == BUILD_IT),
            "{next:?}"
        );
    }

    #[test]
    fn a_plan_that_was_replaced_before_its_card_arrived_is_shown_as_replaced() {
        use crate::workflow_builder::{PlanFace, PlanStanding};
        let mut state = WorkspaceState::new(1);
        let session = state.session_id.clone();
        state.apply_event(&plan_told(&session, "a", PlanStanding::Waiting));
        state.apply_event(&plan_told(&session, "a", PlanStanding::Replaced));
        shows_plan(&mut state, &session, "b");
        state.apply_event(&Event::AgUiSurface {
            session_id: session.clone(),
            widget: plan_card("a"),
        });
        let faces: Vec<_> = saved_cards(&state, &session)
            .iter()
            .map(|card| state.workflow_plans.face(card, false))
            .collect();
        assert_eq!(faces, [PlanFace::Waiting, PlanFace::Replaced]);
    }

    #[test]
    fn without_an_ai_a_prompt_still_goes_out_when_the_group_can_answer() {
        let mut state = WorkspaceState::new(1);
        state.models_loaded = true;
        state.has_active_llm = false;
        assert_eq!(
            state.submit_prompt("What's for dinner?"),
            None,
            "waits for setup"
        );

        let mut state = WorkspaceState::new(1);
        state.models_loaded = true;
        state.has_active_llm = false;
        state.group_can_answer = true;
        assert!(
            state.submit_prompt("What's for dinner?").is_some(),
            "a free computer in the group answers instead"
        );
    }

    #[test]
    fn the_work_log_sits_above_the_answer_in_the_same_reply() {
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let session = state.session_id.clone();
        state.submit_prompt("Find me a soup recipe");
        let mut work = crate::work::WorkActivity::default();
        let args = serde_json::json!({"query": "soup"});
        work.start(crate::work::StepCall {
            id: "c1",
            helper: "",
            helper_name: "",
            tool: "web_search",
            args: &args,
            asks_helper: None,
            title: None,
            at_ms: 0,
        });
        let snapshot = |work: &crate::work::WorkActivity| AgUiEvent::ActivitySnapshot {
            message_id: "work-1".into(),
            activity: crate::LiveActivity::Work(work.clone()),
        };
        team_event(&mut state, &session, snapshot(&work));
        work.finish_step("c1", true, 900);
        team_event(&mut state, &session, snapshot(&work));
        state.apply_event(&Event::AgentChunk {
            session_id: session.clone(),
            text: "Try leek soup.".into(),
        });
        let replies: Vec<&ChatMessage> = state
            .messages
            .iter()
            .filter(|m| m.role == crate::MessageRole::Assistant)
            .collect();
        assert_eq!(replies.len(), 1, "one reply holds the log and the answer");
        assert_eq!(replies[0].text, "Try leek soup.");
        let logs: Vec<&crate::work::WorkActivity> = replies[0]
            .widgets
            .iter()
            .filter_map(|widget| match widget {
                crate::AgUiWidget::WorkLog(work) => Some(work),
                _ => None,
            })
            .collect();
        assert_eq!(logs.len(), 1, "each snapshot replaces the log in place");
        assert_eq!(logs[0].steps[0].state, crate::work::StepState::Done);
    }
}
