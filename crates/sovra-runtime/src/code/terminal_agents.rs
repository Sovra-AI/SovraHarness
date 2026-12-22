//! The Code actor owns discovery, local handshakes and provider dashboards.
//! A discovered process is never a Sovra session. Nothing is sent to its PTY.
#[cfg(target_os = "linux")]
mod bridge;
mod discovery;
#[cfg(target_os = "linux")]
pub use bridge::run_terminal_hook;

use super::{Actor, CodeConfig, CodeEvent, console, engine};
use async_channel::{Receiver, Sender};
use sovra_core::code::{
    console::{ConsoleScreen, FIRST, may_open},
    projects,
    terminal_agents::{Agent, Approval, Provider, Setup, Snapshot},
};
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio::{sync::oneshot, task::JoinHandle};

const GONE: &str =
    "That terminal request has ended. Check the agent’s terminal for its latest status.";

pub(super) enum News {
    Scanned {
        projects: Vec<String>,
        agents: Vec<Agent>,
        setup: Vec<Setup>,
        #[cfg(target_os = "linux")]
        waiting: Vec<bridge::Call>,
    },
    #[cfg(target_os = "linux")]
    Configured(Provider, bool, Result<String, String>),
    #[cfg(target_os = "linux")]
    Request(bridge::Call),
    #[cfg(target_os = "linux")]
    Closed(String),
}

struct Pending {
    agent: String,
    provider: Provider,
    folder: String,
    approval: Approval,
    answer: oneshot::Sender<bool>,
}

pub(super) struct Monitor {
    folders: Vec<String>,
    home: Option<PathBuf>,
    claude: Option<PathBuf>,
    scan: Option<JoinHandle<()>>,
    again: bool,
    news: Sender<News>,
    current: Snapshot,
    pending: HashMap<String, Pending>,
    #[cfg(target_os = "linux")]
    hooks: Option<bridge::Hooks>,
    #[cfg(target_os = "linux")]
    waiting: Vec<bridge::Call>,
}

impl Monitor {
    pub(super) fn new(config: Option<&CodeConfig>) -> (Self, Receiver<News>) {
        let (news, rx) = async_channel::bounded(128);
        let home = config.and_then(|c| c.home.clone());
        let claude = home.as_ref().map(|h| {
            config
                .and_then(|c| c.variables.get("CLAUDE_CONFIG_DIR"))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| h.join(".claude"))
        });
        (
            Self {
                #[cfg(target_os = "linux")]
                hooks: config.and_then(|c| bridge::Hooks::new(c, claude.as_deref()?, news.clone())),
                #[cfg(target_os = "linux")]
                waiting: Vec::new(),
                folders: Vec::new(),
                home,
                claude,
                scan: None,
                again: false,
                news,
                current: Snapshot::default(),
                pending: HashMap::new(),
            },
            rx,
        )
    }

    pub(super) fn configure(&mut self, provider: Provider, enable: bool) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Some(hooks) = &mut self.hooks {
            return hooks.configure(provider, enable);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (provider, enable);
        Err("Use the helper’s own terminal for permissions on this computer.".into())
    }

    pub(super) fn decide(&mut self, agent: &str, request: &str, allow: bool) -> Result<(), String> {
        if self.pending.get(request).is_none_or(|p| p.agent != agent) {
            return Err(GONE.into());
        }
        self.pending
            .remove(request)
            .ok_or(GONE)?
            .answer
            .send(allow)
            .map_err(|_| GONE.into())
    }

    #[cfg(target_os = "linux")]
    fn accept(&mut self, call: bridge::Call) {
        if let Some(pending) = call.bind(&self.current, &self.folders) {
            if let Some(agent) = self
                .current
                .agents
                .iter_mut()
                .find(|a| a.id == pending.agent)
            {
                agent.connected = true;
            }
            self.pending.insert(pending.approval.id.clone(), pending);
        }
    }

    fn snapshot(&mut self) -> Snapshot {
        self.pending.retain(|_, p| {
            !p.answer.is_closed()
                && self.current.agents.iter().any(|a| {
                    a.id == p.agent
                        && a.connected
                        && a.folder == p.folder
                        && a.provider == p.provider
                        && self.folders.contains(&a.project)
                })
        });
        let mut view = self.current.clone();
        for agent in &mut view.agents {
            agent.approvals = self
                .pending
                .values()
                .filter(|p| p.agent == agent.id)
                .map(|p| p.approval.clone())
                .collect();
            agent.approvals.sort_by(|a, b| a.id.cmp(&b.id));
        }
        view.agents.sort_by_key(|a| a.approvals.is_empty());
        view
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(scan) = self.scan.take() {
            scan.abort();
        }
    }
}

impl Actor {
    pub(super) async fn follow_terminal_projects(&mut self, refresh: bool) {
        if self.terminal.home.is_none() {
            return;
        }
        let Some(saved) = self.projects.as_ref() else {
            return;
        };
        let choice = &saved.choice;
        let mut paths = choice
            .chosen
            .iter()
            .cloned()
            .chain(choice.known.iter().rev().cloned())
            .chain(
                self.book
                    .sessions
                    .iter()
                    .filter(|s| !s.archived)
                    .map(sovra_core::code::board::project_of),
            )
            .filter(|p| !choice.hidden.iter().any(|h| projects::same(h, p)))
            .take(512)
            .collect::<Vec<_>>();
        paths.sort();
        paths.dedup();
        let changed = paths != self.terminal.folders;
        if changed {
            self.terminal
                .current
                .agents
                .retain(|a| paths.contains(&a.project));
            self.terminal.folders = paths;
            self.publish_terminals().await;
        }
        if changed || refresh {
            self.scan_terminals(true);
        }
    }

    pub(super) fn scan_terminals(&mut self, again: bool) {
        let monitor = &mut self.terminal;
        if monitor.home.is_none() || (monitor.folders.is_empty() && !again) {
            return;
        }
        if monitor.scan.is_some() {
            monitor.again |= again;
            return;
        }
        // Only bind requests against a scan begun after they arrived. A new
        // terminal may have started since the last tick, including a second
        // client of the same shared Codex daemon in the same directory.
        #[cfg(target_os = "linux")]
        let waiting = std::mem::take(&mut monitor.waiting);
        let projects = monitor.folders.clone();
        let claude = monitor.claude.clone();
        let news = monitor.news.clone();
        #[cfg(target_os = "linux")]
        let config = monitor.hooks.as_ref().map(|h| h.config.clone());
        monitor.scan = Some(self.spawner.spawn(async move {
            let agents = if projects.is_empty() {
                Vec::new()
            } else {
                discovery::scan(&projects, claude.as_deref()).await
            };
            #[cfg(target_os = "linux")]
            let setup = if let Some(config) = config {
                tokio::task::spawn_blocking(move || config.status())
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            #[cfg(not(target_os = "linux"))]
            let setup = Vec::new();
            let _ = news
                .send(News::Scanned {
                    projects,
                    agents,
                    setup,
                    #[cfg(target_os = "linux")]
                    waiting,
                })
                .await;
        }));
    }

    pub(super) async fn terminal_update(&mut self, change: News) {
        let monitor = &mut self.terminal;
        match change {
            News::Scanned {
                projects,
                mut agents,
                setup,
                #[cfg(target_os = "linux")]
                waiting,
            } => {
                monitor.scan.take();
                if projects == monitor.folders {
                    for agent in &mut agents {
                        agent.connected = setup
                            .iter()
                            .any(|s| s.provider == agent.provider && s.enabled)
                            && monitor.current.agents.iter().any(|prev| {
                                prev.connected
                                    && prev.id == agent.id
                                    && prev.provider == agent.provider
                                    && prev.folder == agent.folder
                            });
                    }
                    monitor.current.agents = agents;
                    monitor.current.setup = setup;
                    #[cfg(target_os = "linux")]
                    for call in waiting {
                        monitor.accept(call);
                    }
                    #[cfg(target_os = "linux")]
                    if let Some(hooks) = &mut monitor.hooks {
                        let listen =
                            !projects.is_empty() && monitor.current.setup.iter().any(|s| s.enabled);
                        if let Err(problem) = hooks.listen(listen) {
                            monitor.current.message = Some(problem);
                        }
                    }
                }
                if std::mem::take(&mut monitor.again) {
                    self.scan_terminals(true);
                }
            }
            #[cfg(target_os = "linux")]
            News::Configured(provider, enable, result) => {
                if !enable && result.is_ok() {
                    for agent in &mut monitor.current.agents {
                        if agent.provider == provider {
                            agent.connected = false;
                        }
                    }
                }
                monitor.current.message = Some(result.unwrap_or_else(std::convert::identity));

                self.scan_terminals(true);
            }
            #[cfg(target_os = "linux")]
            News::Request(call) => {
                if !monitor.folders.is_empty() && monitor.waiting.len() < 24 {
                    monitor.waiting.push(call);
                    self.scan_terminals(true);
                }
            }
            #[cfg(target_os = "linux")]
            News::Closed(id) => {
                monitor.pending.remove(&id);
            }
        }
        self.publish_terminals().await;
    }

    pub(super) async fn publish_terminals(&mut self) {
        let view = self.terminal.snapshot();
        if self.events.with_board(|board| *board.terminal == view) {
            return;
        }
        let stale = self
            .consoles
            .keys()
            .filter(|(id, _)| {
                id.starts_with("terminal-") && !view.agents.iter().any(|a| &a.id == id)
            })
            .cloned()
            .collect::<Vec<_>>();
        for key in stale {
            self.consoles.remove(&key);
            self.emit(CodeEvent::Console {
                session_id: key.0,
                console: key.1,
                screen: None,
            })
            .await;
        }
        self.emit(CodeEvent::TerminalAgents(Arc::new(view))).await;
    }

    pub(super) async fn open_dashboard(&mut self, agent: String, cols: u16, rows: u16) {
        let result = self.start_dashboard(&agent, cols, rows).await;
        let screen = result.unwrap_or_else(|message| ConsoleScreen {
            ended: Some(message),
            ..ConsoleScreen::default()
        });
        self.emit(CodeEvent::Console {
            session_id: agent,
            console: FIRST,
            screen: Some(screen),
        })
        .await;
    }

    async fn start_dashboard(
        &mut self,
        id: &str,
        cols: u16,
        rows: u16,
    ) -> Result<ConsoleScreen, String> {
        let missing = "That helper is no longer running here. Refresh the list.";
        let previous = self
            .terminal
            .current
            .agents
            .iter()
            .find(|a| a.id == id)
            .ok_or(missing)?;
        let key = (id.to_owned(), FIRST);
        if let Some(open) = self.consoles.get(&key) {
            return Ok(open.screen());
        }
        may_open(0, self.consoles.len())?;
        let fresh = discovery::scan(&self.terminal.folders, self.terminal.claude.as_deref()).await;
        let current = fresh
            .iter()
            .find(|a| {
                a.id == id
                    && a.provider == previous.provider
                    && a.project == previous.project
                    && a.folder == previous.folder
                    && a.claude_job == previous.claude_job
            })
            .ok_or(missing)?;
        let args = dashboard_args(current)
            .ok_or("Use the helper’s original terminal for this session.")?;
        let reach = self.reach();
        let path = engine::search_path(reach.environment.as_ref(), reach.home.as_deref()).await;
        let vars = match &reach.environment {
            Some(env) => env.variables().await,
            None => Vec::new(),
        };
        let name = current.provider.program();
        let command =
            tokio::task::spawn_blocking(move || crate::mcp::resolve_program(name, path.as_ref()))
                .await
                .map_err(|_| missing)?;
        if !std::path::Path::new(&command).is_absolute() {
            return Err(format!(
                "Couldn’t find {name}. Open the original terminal or check your login path."
            ));
        }
        let program = console::Program {
            command,
            args,
            variables: vars,
            after: Box::new(|_| {}),
        };
        let console = console::Console::run(
            program,
            std::path::Path::new(&current.folder),
            cols,
            rows,
            id.to_owned(),
            self.events.clone(),
            &self.spawner,
        )?;
        let screen = console.screen();
        self.consoles.insert(key, console);
        Ok(screen)
    }
}

fn dashboard_args(agent: &Agent) -> Option<Vec<std::ffi::OsString>> {
    Some(match agent.provider {
        Provider::Claude => {
            if let Some(job) = agent
                .claude_job
                .as_ref()
                .filter(|j| j.len() == 8 && j.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                vec!["attach".into(), job.into()]
            } else {
                vec!["agents".into()]
            }
        }
        Provider::Grok => vec!["dashboard".into()],
        Provider::Codex => vec!["agents".into()],
        Provider::Antigravity => vec!["agentview".into()],
        Provider::Gemini | Provider::OpenCode => return None,
    })
}
