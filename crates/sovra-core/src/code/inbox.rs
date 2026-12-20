//! Messages typed while the helper works, after `OpenCode`'s session inbox. A
//! steered message goes in before the helper's next model call, even mid-work; a
//! queued one waits until the turn ends and then goes out as the next request,
//! one at a time.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// When a message typed while the helper works is delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Delivery {
    /// Before the helper's next model call (Enter while it works).
    Steer,
    /// When the turn ends, as the next request (⌘Enter while it works).
    Queue,
    /// Kept from a turn that was stopped or failed: sent only when the developer
    /// says so, never on its own.
    Held,
}

/// One waiting message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedMessage {
    pub id: u64,
    pub text: String,
    pub delivery: Delivery,
}

/// Waiting messages, oldest first. Bounded so a stuck turn can't collect
/// without end.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inbox {
    next_id: u64,
    messages: Vec<QueuedMessage>,
}

/// More than this many waiting messages is refused.
pub const MAX_WAITING: usize = 20;

impl Inbox {
    pub fn messages(&self) -> &[QueuedMessage] {
        &self.messages
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Adds a message; `None` when the inbox is full or the text is blank.
    pub fn push(&mut self, text: &str, delivery: Delivery) -> Option<u64> {
        let text = text.trim();
        if text.is_empty() || self.messages.len() >= MAX_WAITING {
            return None;
        }
        self.next_id += 1;
        self.messages.push(QueuedMessage {
            id: self.next_id,
            text: text.to_owned(),
            delivery,
        });
        Some(self.next_id)
    }

    /// Puts back messages that waited when Sovra stopped. They are held: nothing is
    /// sent by itself. All of them are taken, even above [`MAX_WAITING`].
    pub fn put_back(&mut self, messages: Vec<QueuedMessage>) {
        for message in messages {
            self.next_id += 1;
            self.messages.push(QueuedMessage {
                id: self.next_id,
                text: message.text,
                delivery: Delivery::Held,
            });
        }
    }

    /// The person carries on after Sovra stopped: messages put back held go again as
    /// they were meant to (`meant`, from before), each after the request in hand.
    /// Whether any changed.
    pub fn release(&mut self, meant: &[QueuedMessage]) -> bool {
        let mut changed = false;
        for message in &mut self.messages {
            let wanted = meant
                .iter()
                .any(|before| before.text == message.text && before.delivery != Delivery::Held);
            if wanted && message.delivery == Delivery::Held {
                message.delivery = Delivery::Queue;
                changed = true;
            }
        }
        changed
    }

    /// Removes a message; whether it was there.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.messages.len();
        self.messages.retain(|message| message.id != id);
        self.messages.len() != before
    }

    /// Takes one message out to send it now.
    pub fn take(&mut self, id: u64) -> Option<String> {
        let index = self.messages.iter().position(|message| message.id == id)?;
        Some(self.messages.remove(index).text)
    }

    /// Moves a queued message forward so it goes in at the next step.
    pub fn steer(&mut self, id: u64) -> bool {
        match self.messages.iter_mut().find(|message| message.id == id) {
            Some(message) => {
                message.delivery = Delivery::Steer;
                true
            }
            None => false,
        }
    }

    /// Takes every steered message, oldest first, for the next model call.
    pub fn take_steering(&mut self) -> Vec<String> {
        let (steer, keep) = std::mem::take(&mut self.messages)
            .into_iter()
            .partition(|message| message.delivery == Delivery::Steer);
        self.messages = keep;
        steer
            .into_iter()
            .map(|message: QueuedMessage| message.text)
            .collect()
    }

    /// Takes the oldest message still waiting to send as the next request once a
    /// turn ended. A steered one is here when the turn had no later step to take it
    /// in (another company's engine never does). Held messages stay.
    pub fn take_next(&mut self) -> Option<String> {
        let index = self
            .messages
            .iter()
            .position(|message| message.delivery != Delivery::Held)?;
        Some(self.messages.remove(index).text)
    }

    /// The turn was stopped or failed: nothing typed meanwhile may slip into
    /// whatever request comes next, so every waiting message is held.
    pub fn hold(&mut self) -> bool {
        let mut changed = false;
        for message in &mut self.messages {
            if message.delivery != Delivery::Held {
                message.delivery = Delivery::Held;
                changed = true;
            }
        }
        changed
    }
}

/// The request text for messages steered in between steps.
pub fn steering_prompt(messages: &[String]) -> String {
    messages.join("\n\n")
}

/// Adds steered messages to a tool's report, so the helper reads them before its
/// next model call and they stay in its history.
pub fn with_steering(mut report: Value, messages: &[String]) -> Value {
    if messages.is_empty() {
        return report;
    }
    let note = format!(
        "While you worked, the developer sent: {} Take it into account now; it may \
         change what you do next.",
        steering_prompt(messages)
    );
    if let Value::Object(map) = &mut report {
        map.insert("developer_message".into(), Value::String(note));
        report
    } else {
        serde_json::json!({ "result": report, "developer_message": note })
    }
}

#[cfg(test)]
mod release_tests {
    use super::*;

    #[test]
    fn carrying_on_sends_what_was_queued_and_keeps_what_was_held() {
        let message = |text: &str, delivery| QueuedMessage {
            id: 0,
            text: text.into(),
            delivery,
        };
        let before = [
            message("then run the tests", Delivery::Queue),
            message("and say hi", Delivery::Steer),
            message("held already", Delivery::Held),
        ];
        let mut inbox = Inbox::default();
        inbox.put_back(before.to_vec());
        assert_eq!(inbox.take_next(), None);
        assert!(inbox.release(&before));
        assert_eq!(inbox.take_next().as_deref(), Some("then run the tests"));
        assert_eq!(inbox.take_next().as_deref(), Some("and say hi"));
        assert_eq!(inbox.take_next(), None);
        assert!(!inbox.release(&before));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steered_messages_go_first_and_queued_ones_wait() {
        let mut inbox = Inbox::default();
        let first = inbox.push("use tabs", Delivery::Steer).unwrap();
        let queued = inbox
            .push("then write the README", Delivery::Queue)
            .unwrap();
        inbox.push("and keep it short", Delivery::Steer);
        assert_ne!(first, queued);
        assert_eq!(inbox.take_steering(), ["use tabs", "and keep it short"]);
        assert_eq!(inbox.take_steering(), Vec::<String>::new());
        assert_eq!(inbox.take_next().as_deref(), Some("then write the README"));
        assert!(inbox.is_empty());
    }

    #[test]
    fn blank_and_overflowing_messages_are_refused() {
        let mut inbox = Inbox::default();
        assert_eq!(inbox.push("   ", Delivery::Steer), None);
        for n in 0..MAX_WAITING {
            assert!(inbox.push(&format!("{n}"), Delivery::Queue).is_some());
        }
        assert_eq!(inbox.push("one more", Delivery::Queue), None);
    }

    #[test]
    fn a_queued_message_can_be_sent_now_or_removed() {
        let mut inbox = Inbox::default();
        let a = inbox.push("a", Delivery::Queue).unwrap();
        let b = inbox.push("b", Delivery::Queue).unwrap();
        assert!(inbox.steer(b));
        assert_eq!(inbox.take_steering(), ["b"]);
        let c = inbox.push("c", Delivery::Queue).unwrap();
        assert_eq!(inbox.take(c).as_deref(), Some("c"));
        assert_eq!(inbox.take(c), None);
        assert!(inbox.remove(a));
        assert!(!inbox.remove(a));
        assert!(!inbox.steer(a));
    }

    #[test]
    fn a_stopped_turn_holds_every_waiting_message() {
        let mut inbox = Inbox::default();
        let a = inbox.push("a", Delivery::Steer).unwrap();
        inbox.push("b", Delivery::Queue);
        assert!(inbox.hold());
        assert!(!inbox.hold());
        assert_eq!(inbox.take_steering(), Vec::<String>::new());
        assert_eq!(inbox.take_next(), None);
        // Only the developer sends a held message.
        assert!(inbox.steer(a));
        assert_eq!(inbox.take_steering(), ["a"]);
        assert_eq!(inbox.take(a + 1).as_deref(), Some("b"));
    }

    #[test]
    fn steering_rides_on_the_tool_report() {
        let report = with_steering(
            serde_json::json!({ "status": "ok", "output": "done" }),
            &["use tabs".into()],
        );
        assert_eq!(report["status"], "ok");
        assert!(
            report["developer_message"]
                .as_str()
                .unwrap()
                .contains("use tabs")
        );
        let plain = serde_json::json!({ "status": "ok" });
        assert_eq!(with_steering(plain.clone(), &[]), plain);
    }
}
