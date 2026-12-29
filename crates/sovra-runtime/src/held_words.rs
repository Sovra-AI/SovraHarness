//! What a reply says is kept back while it is not known yet whether it stands.
//!
//! A message that asks for something regular is tried as a workflow first. When a workflow
//! cannot do it, the same message is answered as an ordinary one, and "no workflow was made"
//! is nothing the person needs to read before that. What the helper does is shown as it
//! happens, so that they see it is at work.

use std::future::Future;

use async_channel::{Receiver, Sender};
use sovra_core::Event;

/// The words of a reply that nobody has read yet, and its end.
#[derive(Debug, Default)]
pub(crate) struct Held(Vec<Event>);

impl Held {
    pub(crate) fn words(&self) -> String {
        self.0
            .iter()
            .filter_map(|event| match event {
                Event::AgentChunk { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The reply stands: everything kept back is said.
    pub(crate) async fn say(self, events: &Sender<Event>) {
        for event in self.0 {
            let _ = events.send(event).await;
        }
    }

    async fn take(&mut self, event: Event, events: &Sender<Event>) {
        if matches!(
            event,
            Event::AgentChunk { .. } | Event::AgentCompleted { .. }
        ) {
            self.0.push(event);
            return;
        }
        // The reply broke off, and what it said until then stands before the reason.
        if matches!(event, Event::AgentError { .. }) {
            std::mem::take(self).say(events).await;
        }
        let _ = events.send(event).await;
    }
}

/// Runs `run` to its end. What it sends through `relayed` goes on to `events`, but for its
/// words, which are given back with what `run` gave.
pub(crate) async fn until_it_ends<T>(
    run: impl Future<Output = T>,
    relayed: &Receiver<Event>,
    events: &Sender<Event>,
) -> (T, Held) {
    let mut held = Held::default();
    let mut run = std::pin::pin!(run);
    let ended = loop {
        tokio::select! {
            // Events first, so that they stay in order.
            biased;
            Ok(event) = relayed.recv() => held.take(event, events).await,
            ended = &mut run => break ended,
        }
    };
    while let Ok(event) = relayed.try_recv() {
        held.take(event, events).await;
    }
    (ended, held)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(text: &str) -> Event {
        Event::AgentChunk {
            session_id: "chat".into(),
            text: text.into(),
        }
    }

    fn completed() -> Event {
        Event::AgentCompleted {
            session_id: "chat".into(),
        }
    }

    async fn run(sent: Vec<Event>) -> (Held, Receiver<Event>, Sender<Event>) {
        let (relay, relayed) = crate::quiet_deadline::relay();
        let (events, seen) = async_channel::unbounded();
        let work = async {
            for event in sent {
                relay.send(event).await.unwrap();
            }
        };
        let ((), held) = until_it_ends(work, &relayed, &events).await;
        (held, seen, events)
    }

    fn all(seen: &Receiver<Event>) -> Vec<Event> {
        std::iter::from_fn(|| seen.try_recv().ok()).collect()
    }

    #[tokio::test]
    async fn words_wait_and_everything_else_is_shown_as_it_happens() {
        let working = Event::AgentReconnecting {
            session_id: "chat".into(),
        };
        let sent = vec![
            chunk("No "),
            working.clone(),
            chunk("workflow."),
            completed(),
        ];
        let (held, seen, events) = run(sent).await;
        assert_eq!(all(&seen), [working]);
        assert_eq!(held.words(), "No workflow.");
        held.say(&events).await;
        assert_eq!(all(&seen), [chunk("No "), chunk("workflow."), completed()]);
    }

    #[tokio::test]
    async fn a_reply_that_breaks_off_keeps_its_words_before_the_reason() {
        let error = Event::AgentError {
            session_id: "chat".into(),
            message: "The AI stopped responding.".into(),
        };
        let (held, seen, _events) = run(vec![chunk("I am"), error.clone()]).await;
        assert_eq!(all(&seen), [chunk("I am"), error]);
        assert_eq!(held.words(), "");
    }
}
