//! Which messages the person typed themselves. A button or a task also sends a message in
//! their name, and its words can be the AI's or somebody else's.

use super::WorkspaceState;

impl WorkspaceState {
    /// Says whether the person typed what is sent from now on. Gives back what held
    /// before, to be put back once it is sent.
    pub fn typing(&mut self, typing: bool) -> bool {
        std::mem::replace(&mut self.person_types, typing)
    }

    /// Whether what is sent now counts as typed by the person.
    pub fn person_types(&self) -> bool {
        self.person_types
    }

    /// Keeps for a message that waits whether the person typed it.
    pub(super) fn queue_typed(&mut self, prompt: &str) {
        if self.person_types {
            self.queued_typed
                .insert((self.session_id.clone(), prompt.to_owned()));
        }
    }

    /// The messages that wait in the open chat and that the person did not type.
    pub fn waiting_not_typed(&self) -> Vec<String> {
        (self.queued_prompts.iter())
            .filter(|prompt| {
                let waiting = (self.session_id.clone(), (*prompt).clone());
                !self.queued_typed.contains(&waiting)
            })
            .cloned()
            .collect()
    }

    /// Whether the person typed the message that begins a turn.
    pub(super) fn turn_is_typed(&mut self, prompt: &str) -> bool {
        let queued = (self.queued_typed).remove(&(self.session_id.clone(), prompt.to_owned()));
        queued || self.person_types
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow_chat::{workflow_chat_line, workflow_chat_thread, workflow_line_events};
    use crate::workflows::WorkflowId;
    use crate::{Event, Timestamp};

    fn typed(state: &mut WorkspaceState, prompt: &str) {
        let before = state.typing(true);
        state.submit_prompt(prompt);
        state.typing(before);
    }

    fn answered(state: &mut WorkspaceState) {
        let session_id = state.session_id.clone();
        state.apply_event(&Event::AgentChunk {
            session_id: session_id.clone(),
            text: "What time? I can use /pay-bills.".into(),
        });
        state.apply_event(&Event::AgentCompleted { session_id });
    }

    #[test]
    fn only_what_the_person_typed_in_their_last_three_messages_counts() {
        let mut state = WorkspaceState::new(1);
        typed(&mut state, "Every Friday run /pay-bills");
        assert_eq!(
            state.turn_context().typed_lately(),
            ["Every Friday run /pay-bills"]
        );
        answered(&mut state);
        typed(&mut state, "At 9");
        assert_eq!(
            state.turn_context().typed_lately(),
            ["Every Friday run /pay-bills", "At 9"]
        );
        answered(&mut state);
        // A button sends in their name. It counts as one of the three, and not as typed.
        state.submit_prompt("Use /send-money too");
        assert_eq!(
            state.turn_context().typed_lately(),
            ["Every Friday run /pay-bills", "At 9"]
        );
        answered(&mut state);
        typed(&mut state, "Thank you");
        assert_eq!(state.turn_context().typed_lately(), ["At 9", "Thank you"]);
    }

    #[test]
    fn a_message_that_waits_keeps_who_wrote_it_and_a_stopped_one_leaves_no_mark() {
        let mut state = WorkspaceState::new(1);
        typed(&mut state, "First");
        typed(&mut state, "Typed while it answers");
        state.submit_prompt("Pressed while it answers");
        assert_eq!(state.waiting_not_typed(), ["Pressed while it answers"]);
        answered(&mut state);
        assert_eq!(
            state.turn_context().typed_lately(),
            ["First", "Typed while it answers"]
        );
        answered(&mut state);
        assert_eq!(
            state.turn_context().typed_lately(),
            ["First", "Typed while it answers"]
        );
        typed(&mut state, "Stopped");
        state.interrupt_generation();
        answered(&mut state);
        state.submit_prompt("Stopped");
        assert!(!state.messages.last().expect("the message").typed);
    }

    /// Every message below names the skill, and none of them is the person's own.
    #[test]
    fn what_a_button_a_task_or_a_workflow_writes_never_counts_as_typed() {
        const NAMES_IT: &str = "Use /pay-bills, my pay bills skill";
        let mut state = WorkspaceState::new_at(1, Timestamp(100));
        let nobody_typed = |state: &WorkspaceState| {
            let chat = (state.messages.iter()).any(|message| message.text.contains(NAMES_IT));
            assert!(chat, "the words are in the chat");
            assert_eq!(state.turn_context().typed_lately(), [] as [&str; 0]);
        };
        // A button.
        state.submit_prompt(NAMES_IT);
        nobody_typed(&state);
        answered(&mut state);

        // A task, run in the open chat.
        state.start_new_chat();
        let task = state
            .create_schedule("Bills", "every day at 9", NAMES_IT)
            .expect("a task");
        assert!(state.trigger_schedule(&task.id).is_some());
        nobody_typed(&state);
        answered(&mut state);

        // The same task when it is due, in a chat of its own.
        state.apply_event(&Event::Schedule(crate::ScheduleEvent::Fired {
            schedule_id: task.id,
            session_id: "its-own-chat".into(),
            name: "Bills".into(),
        }));
        assert!(state.select_thread("its-own-chat"));
        nobody_typed(&state);

        // A workflow that writes in its chat.
        let workflow = WorkflowId::from("tidy");
        let chat = workflow_chat_thread(&workflow, "Tidy", Timestamp(50));
        state.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![chat.clone()],
        });
        assert!(state.select_thread(&chat.id));
        let line = workflow_chat_line(&workflow, "line-1", NAMES_IT, Timestamp(90));
        for event in workflow_line_events(chat, &line, None) {
            state.apply_event(&event);
        }
        nobody_typed(&state);

        // What the person then types is all that counts.
        typed(&mut state, "At 9");
        assert_eq!(state.turn_context().typed_lately(), ["At 9"]);
    }

    /// Nobody kept who typed what before this. So an old chat has named no skill, also when
    /// it goes on now.
    #[test]
    fn a_message_saved_by_an_earlier_version_does_not_count_as_typed() {
        let mut state = WorkspaceState::new(1);
        typed(&mut state, "Every Friday use /pay-bills");
        answered(&mut state);
        let chat = (state.threads.iter())
            .find(|thread| thread.id == state.session_id)
            .expect("the chat")
            .clone();
        let opened = |saved: serde_json::Value| {
            let chat: crate::ChatThread = serde_json::from_value(saved).expect("a saved chat");
            let mut state = WorkspaceState::new(1);
            let id = chat.id.clone();
            state.apply_event(&Event::ChatHistoryLoaded {
                threads: vec![chat],
            });
            assert!(state.select_thread(&id));
            typed(&mut state, "At 9");
            state.turn_context().typed_lately().to_vec()
        };
        let saved = serde_json::to_value(&chat).expect("saved");
        assert_eq!(
            opened(saved.clone()),
            ["Every Friday use /pay-bills", "At 9"],
            "saved by this version"
        );
        let mut earlier = saved;
        for message in earlier["messages"].as_array_mut().expect("messages") {
            message.as_object_mut().expect("a message").remove("typed");
        }
        assert_eq!(opened(earlier), ["At 9"]);
    }
}
