//! Watch only the session the person opened. A refresh may change its activity,
//! but a reused process ID must never redirect a message to another session.
use super::{Actor, Agent, Approval, Monitor, News, Provider, oneshot};
use crate::code::engine::delivery;
use sovra_core::code::terminal_agents::{Conversation, Entry};
use std::{collections::BTreeMap, sync::Arc};
use tokio::task::JoinHandle;

type Target = (String, Provider, String, Option<String>);
fn target(agent: &Agent) -> Target {
    (
        agent.id.clone(),
        agent.provider,
        agent.folder.clone(),
        agent.session_id.clone(),
    )
}

#[derive(Default)]
pub(super) struct State {
    selected: Option<Target>,
    loading: Option<JoinHandle<()>>,
    threads: BTreeMap<Target, Thread>,
}

#[derive(Default)]
struct Thread {
    view: Conversation,
    task: Option<JoinHandle<()>>,
    approval: Option<(Approval, oneshot::Sender<bool>)>,
}

impl Drop for Thread {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(task) = self.loading.take() {
            task.abort();
        }
    }
}

pub(in crate::code) enum Update {
    Read(Target, Vec<Entry>),
    Request(Target, Approval, oneshot::Sender<bool>),
    Done(Target, String, Result<String, String>),
}

impl State {
    pub(super) fn attach(&self, agent: &mut Agent) {
        if self.selected.is_none() && self.threads.is_empty() {
            return;
        }
        if let Some(thread) = self.threads.get(&target(agent)) {
            if thread.view.sending && agent.saved {
                agent.saved = false;
                agent.activity = Some("Working".into());
            }
            if let Some((step, tx)) = &thread.approval
                && !tx.is_closed()
            {
                agent.approvals.push(step.clone());
            }
            agent.conversation = Some(Arc::new(thread.view.clone()));
        }
    }

    pub(super) fn answer(&mut self, agent: &str, request: &str, allow: bool) -> bool {
        self.threads.iter_mut().any(|(key, t)| {
            key.0 == agent
                && t.approval
                    .take_if(|(step, _)| step.id == request)
                    .is_some_and(|(_, tx)| tx.send(allow).is_ok())
        })
    }

    pub(super) fn update(&mut self, update: Update) -> bool {
        match update {
            Update::Read(key, entries) => {
                if Some(&key) == self.selected.as_ref() {
                    self.loading.take();
                    self.threads.entry(key).or_default().view.entries = entries;
                }
            }
            Update::Request(key, approval, tx) => {
                if let Some(thread) = self.threads.get_mut(&key)
                    && thread.view.sending
                {
                    thread.approval = Some((approval, tx));
                }
            }
            Update::Done(key, text, result) => {
                if let Some(thread) = self.threads.get_mut(&key) {
                    thread.approval = None;
                    thread.task.take();
                    thread.view.sending = false;
                    if result.is_ok() {
                        thread.view.delivered = Some(text);
                    }
                    thread.view.notice = Some(result.unwrap_or_else(std::convert::identity));
                }
                return true;
            }
        }
        false
    }
}

impl Monitor {
    pub(super) fn refresh_conversation(&mut self, spawner: &tokio::runtime::Handle) {
        let state = &mut self.conversations;
        let Some(key) = state.selected.as_ref() else {
            return;
        };
        let Some(agent) = self
            .current
            .agents
            .iter()
            .find(|a| a.id == key.0 && target(a) == *key)
            .cloned()
        else {
            state.selected = None;
            if let Some(task) = state.loading.take() {
                task.abort();
            }
            state.threads.retain(|_, t| t.view.sending);
            return;
        };
        let thread = state.threads.entry(key.clone()).or_default();
        let (action, help) = delivery::route(&agent);
        thread.view.send_label = action.map(str::to_owned);
        help.clone_into(&mut thread.view.help);
        if state.loading.is_some() {
            return;
        }
        let Some(home) = self.home.clone() else {
            return;
        };
        let claude = self.claude.clone();
        let vars = self.variables.clone();
        let news = self.news.clone();
        let key = key.clone();
        state.loading = Some(spawner.spawn(async move {
            let entries = tokio::task::spawn_blocking(move || {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                let mut entries = match agent.provider {
                    Provider::Claude | Provider::Grok | Provider::Codex => {
                        super::cli_activity::conversation(&agent, &home, claude.as_deref(), &vars)
                    }
                    Provider::OpenCode | Provider::Antigravity | Provider::Gemini => {
                        super::google_open::conversation(&agent, &home, &vars)
                    }
                };
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                let mut entries = {
                    let _ = (agent, home, claude, vars);
                    Vec::<Entry>::new()
                };
                if entries.len() > 40 {
                    entries.drain(..entries.len() - 40);
                }
                entries
            })
            .await
            .unwrap_or_default();
            let _ = news
                .send(News::Conversation(Update::Read(key, entries)))
                .await;
        }));
    }
}

impl Actor {
    pub(in crate::code) fn watch_session(&mut self, id: Option<&str>) {
        let monitor = &mut self.terminal;
        let state = &mut monitor.conversations;
        let selected = monitor
            .current
            .agents
            .iter()
            .find(|a| Some(a.id.as_str()) == id)
            .map(target);
        if state.selected != selected {
            if let Some(task) = state.loading.take() {
                task.abort();
            }
            state.selected = selected;
            state
                .threads
                .retain(|k, t| Some(k) == state.selected.as_ref() || t.view.sending);
        }
        monitor.refresh_conversation(&self.spawner);
    }

    pub(in crate::code) fn message_session(
        &mut self,
        id: &str,
        text: String,
    ) -> Result<(), String> {
        const CHANGED: &str = "This session has changed. Open it again before sending.";
        let reach = self.reach();
        let monitor = &mut self.terminal;
        let agent = monitor
            .current
            .agents
            .iter()
            .find(|a| a.id == id && monitor.folders.contains(&a.project))
            .ok_or(CHANGED)?
            .clone();
        let key = target(&agent);
        let state = &mut monitor.conversations;
        if state.selected.as_ref() != Some(&key)
            || delivery::route(&agent).0.is_none()
            || monitor.pending.values().any(|p| p.agent == id)
        {
            return Err(CHANGED.into());
        }
        if text.trim().is_empty()
            || text.len() > 16384
            || sovra_core::code::visible::hides_something(&text)
        {
            return Err("Enter a message of up to 16 KB without hidden characters.".into());
        }
        if state.threads.values().filter(|t| t.view.sending).count() >= 8 {
            return Err("Eight messages are already in progress. Wait for one to finish.".into());
        }
        let thread = state.threads.get_mut(&key).ok_or(CHANGED)?;
        if thread.view.sending {
            return Err("A message is already in progress.".into());
        }
        thread.view.sending = true;
        thread.view.notice = None;
        thread.view.delivered = None;
        let news = monitor.news.clone();
        thread.task = Some(self.spawner.spawn(async move {
            let request = |approval, reply| {
                news.send(News::Conversation(Update::Request(
                    key.clone(),
                    approval,
                    reply,
                )))
            };
            let result = delivery::send(&reach, &agent, &text, request).await;
            let _ = news
                .send(News::Conversation(Update::Done(key, text, result)))
                .await;
        }));
        Ok(())
    }
}
