//! The apps a chat asks for when there is no plan to say it on: "connect my Notion", or
//! "also add what you find to my Notion page" to a workflow that is open.
//!
//! What a message needs is worked out by [`Needs`], each time anew. What is remembered
//! here is only which message had to wait for an app, so that its line stays there when
//! the app is connected, and the person can go on with what they wrote.

use std::collections::BTreeSet;

use super::{NeedState, Needs, asks_for_a_plan, still_planning};
use crate::agui::{ChatMessage, MessageRole};
use crate::mcp::McpService;

/// How many of the person's messages back one is still followed whose sign-in is open.
const FOLLOWED: usize = 4;

/// What a chat shows under its messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedInChat {
    /// The message it is about, by its id.
    pub message: String,
    pub needs: Needs,
    /// All of it is there now, and this is what the person wanted done with it.
    pub again: Option<String>,
}

/// The message a chat waits with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppsInChat {
    waited: Option<Waited>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Waited {
    message: String,
    /// It was about a workflow, and so there is something to go on with.
    in_a_workflow: bool,
}

impl AppsInChat {
    /// What `chat` shows now. `beside` is whether a workflow is open there that messages
    /// are about, and `opened` are the connections whose own sign-in page is open.
    pub fn now(
        &mut self,
        chat: &[ChatMessage],
        beside: bool,
        services: &[McpService],
        opened: &BTreeSet<String>,
    ) -> Option<AskedInChat> {
        let planning = || still_planning(chat).is_some();
        self.now_unless(planning, chat, beside, services, opened)
    }

    /// `planning` goes through the whole chat, and this is worked out for each piece of a
    /// reply. So it is asked only about a message that needs an app.
    fn now_unless(
        &mut self,
        planning: impl FnOnce() -> bool,
        chat: &[ChatMessage],
        beside: bool,
        services: &[McpService],
        opened: &BTreeSet<String>,
    ) -> Option<AskedInChat> {
        let said: Vec<&ChatMessage> = chat
            .iter()
            .rev()
            .filter(|message| message.role == MessageRole::User)
            .take(FOLLOWED)
            .collect();
        let latest = *said.first()?;
        let needs = Needs::of_message(&latest.text, beside, services, opened);
        // A plan has a card of its own, and says it there.
        let plans = || asks_for_a_plan(&latest.text, None).is_some() || planning();
        if !needs.is_empty() && !plans() {
            if needs.lacks_something() && !self.waits_with(latest) {
                self.waited = Some(Waited {
                    message: latest.id.clone(),
                    in_a_workflow: beside || names_a_workflow(&latest.text),
                });
            }
            if !self.waits_with(latest) {
                return Some(shown(latest, needs, None));
            }
        }
        let waited = self.waited.as_ref()?;
        let (back, message) = said
            .iter()
            .enumerate()
            .find(|(_, message)| message.id == waited.message)?;
        let needs = Needs::named_in(&message.text, services, opened);
        let is_under_way = needs
            .iter()
            .any(|need| matches!(need.state, NeedState::Connecting | NeedState::InTheBrowser));
        if needs.is_empty() || (back > 0 && !is_under_way) {
            return None;
        }
        let goes_on = back == 0 && waited.in_a_workflow && !needs.lacks_something();
        let again = goes_on.then(|| message.text.clone());
        Some(shown(message, needs, again))
    }

    fn waits_with(&self, message: &ChatMessage) -> bool {
        self.waited
            .as_ref()
            .is_some_and(|waited| waited.message == message.id)
    }
}

fn shown(message: &ChatMessage, needs: Needs, again: Option<String>) -> AskedInChat {
    AskedInChat {
        message: message.id.clone(),
        needs,
        again,
    }
}

fn names_a_workflow(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("workflow") || text.contains("automat")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::McpPhase;
    use crate::workflow_builder::testing::{notion, notion_to_change};

    fn says(id: &str, text: &str) -> ChatMessage {
        ChatMessage::user(id, text, "Now")
    }

    fn answers(text: &str) -> ChatMessage {
        ChatMessage::assistant("reply", text, "Now", Vec::new())
    }

    #[test]
    fn a_message_to_a_workflow_waits_for_the_app_and_then_goes_on() {
        let nothing = BTreeSet::new();
        let adds = "also add what you find to my Notion page";
        let chat = [says("1", adds), answers("Connect Notion first.")];
        let mut apps = AppsInChat::default();
        assert_eq!(apps.now(&chat, false, &[], &nothing), None, "no workflow");
        let missing = apps.now(&chat, true, &[], &nothing).unwrap();
        assert_eq!((missing.message.as_str(), &missing.again), ("1", &None));
        // Connected, and may only look: that is still not all of it.
        let looks = apps.now(&chat, true, &[notion()], &nothing).unwrap();
        assert!(looks.needs.lacks_something() && looks.again.is_none());
        let ready = [notion_to_change()];
        let ready_now = apps.now(&chat, true, &ready, &nothing).unwrap();
        assert_eq!(ready_now.again.as_deref(), Some(adds));
        // Written again, there is nothing to wait for.
        let chat = [&chat[..], &[says("2", adds)]].concat();
        assert_eq!(apps.now(&chat, true, &ready, &nothing), None);
    }

    #[test]
    fn the_whole_chat_is_gone_through_only_for_a_message_that_needs_an_app() {
        let (nothing, asked) = (BTreeSet::new(), std::cell::Cell::new(0));
        let planning = || {
            asked.set(asked.get() + 1);
            false
        };
        let mut apps = AppsInChat::default();
        for beside in [false, true] {
            let chat = [says("1", "And how wide is the door?"), answers("80 cm.")];
            let now = apps.now_unless(planning, &chat, beside, &[], &nothing);
            assert_eq!((now, asked.get()), (None, 0));
        }
        let chat = [says("2", "connect my Notion")];
        let now = apps.now_unless(planning, &chat, false, &[], &nothing);
        assert!(now.is_some() && asked.get() == 1);
    }

    #[test]
    fn asking_to_connect_one_stays_said_and_has_nothing_to_go_on_with() {
        let nothing = BTreeSet::new();
        let chat = [says("1", "connect my Notion")];
        let mut apps = AppsInChat::default();
        assert!(apps.now(&chat, false, &[], &nothing).is_some());
        let ready = apps.now(&chat, false, &[notion()], &nothing).unwrap();
        assert!(ready.needs.iter().all(super::super::AppNeed::is_ready));
        assert_eq!(ready.again, None);
    }

    #[test]
    fn a_sign_in_that_is_open_is_followed_while_the_chat_goes_on() {
        let mut waits = notion();
        waits.phase = McpPhase::NeedsSignIn;
        let opened = BTreeSet::from([waits.id.clone()]);
        let mut apps = AppsInChat::default();
        let mut chat = vec![says("1", "connect my Notion")];
        assert!(apps.now(&chat, false, &[], &opened).is_some());
        chat.push(says("2", "what is the weather?"));
        let here = [waits];
        let followed = apps.now(&chat, false, &here, &opened).unwrap();
        assert_eq!(followed.message, "1");
        assert_eq!(apps.now(&chat, false, &here, &BTreeSet::new()), None);
        assert_eq!(apps.now(&chat, false, &[notion()], &opened), None);
    }

    #[test]
    fn a_plan_says_it_on_its_own_card() {
        let mut apps = AppsInChat::default();
        for asks in [
            "/workflow connect my Notion and list my tasks",
            "Change the plan: connect Notion too",
        ] {
            let chat = [says("1", asks)];
            assert_eq!(
                apps.now(&chat, false, &[], &BTreeSet::new()),
                None,
                "{asks}"
            );
        }
    }
}
