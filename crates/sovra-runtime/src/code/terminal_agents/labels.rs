//! The check of what sessions are called, for the ones whose words are new.
use sovra_core::code::terminal_agents::Agent;
use std::{
    collections::HashMap,
    mem,
    sync::{Mutex, PoisonError},
};

/// A title, a summary and an activity.
type Labels = [Option<String>; 3];

struct Checked {
    said: Labels,
    /// What was left of it, if the check changed anything.
    shown: Option<Labels>,
}

/// The labels of the last scan. Each is searched for secrets, hidden characters and
/// words that are not the person's, and nearly all of them are the same every time.
#[derive(Default)]
pub(super) struct Known(Mutex<HashMap<String, Checked>>);

impl Known {
    /// What [`Agent::check_labels`] does to each of them.
    pub(super) fn check(&self, agents: &mut [Agent]) {
        let mut last = mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        let mut now = HashMap::with_capacity(agents.len());
        for agent in agents {
            let (id, checked) = last
                .remove_entry(&agent.id)
                .filter(|(_, checked)| {
                    let [title, summary, activity] = &checked.said;
                    *title == agent.title
                        && *summary == agent.summary
                        && *activity == agent.activity
                })
                .unwrap_or_else(|| {
                    let said = labels(agent);
                    agent.check_labels();
                    let shown = Some(labels(agent)).filter(|shown| *shown != said);
                    (agent.id.clone(), Checked { said, shown })
                });
            if let Some([title, summary, activity]) = &checked.shown {
                agent.title.clone_from(title);
                agent.summary.clone_from(summary);
                agent.activity.clone_from(activity);
            }
            now.insert(id, checked);
        }
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = now;
    }
}

fn labels(agent: &Agent) -> Labels {
    [
        agent.title.clone(),
        agent.summary.clone(),
        agent.activity.clone(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, title: &str) -> Agent {
        Agent {
            id: id.into(),
            title: Some(title.into()),
            activity: Some("Idle".into()),
            ..Agent::default()
        }
    }

    #[test]
    fn known_words_are_shown_as_when_they_were_checked_and_new_ones_are_checked() {
        let known = Known::default();
        let long = "word ".repeat(100);
        let found = [
            session("one", "Garden"),
            session("two", "password=hunter"),
            session("three", &long),
        ];
        let mut right = found.clone();
        right.iter_mut().for_each(Agent::check_labels);
        assert_eq!(right[1].title, None);
        for _ in 0..3 {
            let mut agents = found.clone();
            known.check(&mut agents);
            assert_eq!(agents, right);
        }
        // The same session with other words, and other sessions with the same words.
        let mut agents = [
            session("one", "password=hunter"),
            session("two", "Garden"),
            session("four", "Garden"),
        ];
        known.check(&mut agents);
        assert_eq!(agents[0].title, None);
        assert_eq!(agents[1].title.as_deref(), Some("Garden"));
        assert_eq!(agents[2].title.as_deref(), Some("Garden"));
        // Nothing is kept of a session that is gone.
        assert_eq!(known.0.lock().unwrap().len(), 3);
    }
}
