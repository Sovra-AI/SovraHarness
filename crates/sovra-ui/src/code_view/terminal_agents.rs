//! Live helpers found outside Sovra. Their terminal owns the conversation.
//! Only an outstanding request from the provider can enable a decision.
use super::*;
use agents::caption;
use sovra_core::code::{
    terminal_agents::{Agent, Approval, Provider, Snapshot as Terminals},
    visible::{HIDDEN, visible},
};

#[derive(Default)]
pub(super) struct View {
    pub(super) reveal: Option<String>,
    pub(super) open: Option<String>,
    settings: bool,
    confirm: Option<(Provider, bool)>,
    sent: BTreeSet<String>,
}

impl View {
    pub(super) fn observe(&mut self, terminal: &Terminals) {
        let gone = |id: &mut String| !terminal.agents.iter().any(|a| a.id == *id);
        self.open.take_if(gone);
        self.reveal.take_if(gone);
        self.sent.retain(|id| {
            terminal
                .agents
                .iter()
                .any(|a| a.approvals.iter().any(|step| step.id == *id))
        });
        self.confirm.take_if(|(provider, enable)| {
            !terminal
                .setup
                .iter()
                .any(|s| s.provider == *provider && s.enabled != *enable)
        });
    }
}

pub(super) fn needs_input(agent: &Agent) -> bool {
    agent.needs_input()
}

pub(super) fn waiting(terminal: &Terminals) -> usize {
    terminal
        .agents
        .iter()
        .filter(|agent| needs_input(agent))
        .count()
}

pub(super) fn matches(agent: &Agent, query: &str) -> bool {
    query.is_empty()
        || [
            agent.provider.label(),
            &agent.folder,
            &agent.project,
            agent.branch.as_deref().unwrap_or_default(),
            agent.terminal.as_deref().unwrap_or_default(),
        ]
        .iter()
        .any(|part| part.to_lowercase().contains(query))
}

pub(super) fn status(agent: &Agent) -> String {
    match agent.approvals.len() {
        0 if agent.saved => "Saved".to_owned(),
        0 => agent
            .activity
            .as_deref()
            .map_or_else(|| "Live".to_owned(), |text| visible(text).into_owned()),
        1 => "Needs you".to_owned(),
        n => format!("Needs you · {n} requests"),
    }
}

/// No approval payload in the virtual rail or Git map.
#[derive(Clone)]
pub(super) struct Row {
    id: String,
    title: String,
    status: String,
    waiting: bool,
}

impl Row {
    pub(super) fn new(agent: &Agent) -> Self {
        let provider = agent.provider.label();
        let mut title = provider.to_owned();
        if let Some(branch) = &agent.branch {
            title.push_str(" · ");
            title.push_str(&visible(branch));
        }
        let status = status(agent);
        Self {
            id: agent.id.clone(),
            title,
            status,
            waiting: needs_input(agent),
        }
    }

    pub(super) fn key(&self) -> String {
        format!("terminal-{}-{}-{}", self.id, self.title, self.status)
    }

    pub(super) fn link(&self, place: &str, cx: &Context<CodeView>) -> AnyElement {
        let t = design::tokens(cx);
        let id = self.id.clone();
        let label = format!("Open {}. {}", self.title, self.status);
        design::button(format!("code-terminal-{place}-{id}"), "", cx)
            .ghost()
            .w_full()
            .min_w_0()
            .h_auto()
            .py(t.space.small)
            .accessibility_label(label.clone())
            .tooltip(label)
            .icon(if self.waiting {
                IconName::BellRing
            } else {
                IconName::Bot
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .child(div().w_full().truncate().child(self.title.clone()))
                    .child(caption(self.status.clone(), cx).truncate()),
            )
            .on_click(cx.listener(move |view, _, _, cx| view.open_terminal_agent(&id, cx)))
            .into_any_element()
    }
}

impl CodeView {
    pub(super) fn open_terminal_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            return;
        }
        self.enter_agents(cx);
        self.dispatch(
            CodeCommand::ViewTerminalSession {
                agent: Some(id.to_owned()),
            },
            cx,
        );
        self.overview.panes = false;
        self.terminals.open = Some(id.to_owned());
        self.terminals.reveal = Some(id.to_owned());
        self.terminals.settings = false;
        self.terminals.confirm = None;
    }

    pub(crate) fn open_external_notification(
        &mut self,
        id: &str,
        project: &str,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::is_remote_input(cx) {
            return;
        }
        self.archived = false;
        self.dispatch(
            CodeCommand::ChooseProject {
                folder: project.into(),
            },
            cx,
        );
        self.open_terminal_agent(id, cx);
    }

    pub(super) fn close_terminal_agent(&mut self, cx: &mut Context<Self>) {
        self.terminals.reveal = None;
        if self.terminals.open.take().is_some() {
            self.dispatch(CodeCommand::ViewTerminalSession { agent: None }, cx);
        }
    }

    pub(super) fn send_terminal_message(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        if self.terminals.open.as_deref() != Some(id)
            || crate::remote_control_view::is_remote_input(cx)
        {
            return;
        }
        self.dispatch(
            CodeCommand::MessageTerminalSession {
                agent: id.into(),
                text: sovra_core::code::terminal_agents::Message(text),
            },
            cx,
        );
    }

    pub(super) fn terminal_tools(&self, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .gap(t.space.compact)
            .flex_wrap()
            .min_w_0()
            .child(
                design::button(
                    "code-terminal-settings",
                    if self.width_class == design::WidthClass::Compact {
                        ""
                    } else {
                        "Connections"
                    },
                    cx,
                )
                .accessibility_label("Connections")
                .icon(IconName::Bot)
                .ghost()
                .tooltip("Connect coding helpers and review approvals")
                .selected(self.terminals.settings)
                .toggled(self.terminals.settings)
                .on_click(cx.listener(|view, _, _, cx| {
                    if crate::remote_control_view::is_remote_input(cx) {
                        return;
                    }
                    view.terminals.settings = !view.terminals.settings;
                    if view.terminals.settings {
                        view.look_for_helpers(cx);
                    }
                    view.terminals.confirm = None;
                    cx.notify();
                })),
            )
            .child(
                design::button("code-terminal-refresh", "", cx)
                    .icon(IconName::RefreshCw)
                    .ghost()
                    .accessibility_label("Find terminal agents again")
                    .tooltip("Find terminal agents again")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.dispatch(CodeCommand::RefreshTerminalAgents, cx);
                    })),
            )
            .into_any_element()
    }

    pub(super) fn terminal_settings(
        &self,
        terminal: &Terminals,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        // Setup feedback belongs with the connection controls. Failed commands
        // also use the workspace's normal error and retry path.
        if !self.terminals.settings {
            return None;
        }
        let t = design::tokens(cx);
        let mut panel = v_flex()
            .w_full()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .rounded(t.radius.card);
        if let Some(message) = &terminal.message {
            panel = panel.child(
                div()
                    .id("code-terminal-message")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(message.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(message.clone()),
            );
        }
        let hint = if terminal.setup.is_empty() {
            "If you started a helper in a terminal, review its requests there."
        } else {
            "Choose which helpers can send requests here. This applies to all your open projects."
        };
        panel = panel
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Approval connections"),
            )
            .child(
                caption(hint, cx)
                    .id("code-terminal-approval-hint")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(hint),
            );
        if let Some((provider, enable)) = self.terminals.confirm {
            let name = provider.label();
            let explanation = if enable {
                let scope = if provider == Provider::Antigravity {
                    "In open projects, Sovra asks before each run_command call, even when Antigravity would run it without asking."
                } else {
                    "Sovra can show approval requests for open projects."
                };
                format!(
                    "Connect {name}? This changes your {name} settings for this user account. {scope} You may need to trust the change or restart {name}."
                )
            } else {
                format!(
                    "Disconnect {name}? This removes Sovra’s connection from your {name} settings. New requests stay in {name}."
                )
            };
            panel = panel
                .child(div().w_full().whitespace_normal().child(explanation))
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button(
                                "code-terminal-configure-confirm",
                                if enable { "Connect" } else { "Disconnect" },
                                cx,
                            )
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    if !crate::remote_control_view::is_remote_input(cx)
                                        && view.terminals.confirm == Some((provider, enable))
                                    {
                                        view.terminals.confirm = None;
                                        view.dispatch(
                                            CodeCommand::TerminalSetup { provider, enable },
                                            cx,
                                        );
                                    }
                                },
                            )),
                        )
                        .child(
                            design::button("code-terminal-configure-cancel", "Cancel", cx)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.terminals.confirm = None;
                                    cx.notify();
                                })),
                        ),
                );
        } else {
            for setup in &terminal.setup {
                let provider = setup.provider;
                let enable = !setup.enabled;
                let action = if enable { "Connect" } else { "Disconnect" };
                panel = panel.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex_basis(t.layout.card_min_width)
                                .whitespace_normal()
                                .child(provider.label()),
                        )
                        .child(
                            design::button(
                                format!("code-terminal-configure-{provider:?}"),
                                action,
                                cx,
                            )
                            .accessibility_label(format!("{action} {} approvals", provider.label()))
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    if !crate::remote_control_view::is_remote_input(cx) {
                                        view.terminals.confirm = Some((provider, enable));
                                        cx.notify();
                                    }
                                },
                            )),
                        ),
                );
            }
        }
        if self.terminals.confirm.is_none() {
            panel = panel
                .child(div().sovra_text(TextRole::SectionTitle, cx).child("Coding helpers"))
                .child(caption(
                    "Choose a helper to start a session. In supported OpenCode sessions, you can review requests in the conversation.",
                    cx,
                ));
            let helpers = self.helper_rows(cx);
            for provider in [
                Provider::Antigravity,
                Provider::OpenCode,
                Provider::Claude,
                Provider::Codex,
                Provider::Grok,
            ] {
                let id = if provider == Provider::Antigravity {
                    "antigravity"
                } else {
                    provider.program()
                };
                let Some(engine) = sovra_core::code::engine::engine(id) else {
                    continue;
                };
                let row = helpers
                    .as_ref()
                    .and_then(|items| items.iter().find(|row| row.id == Some(id)));
                let state = row.map_or("Checking…", |row| row.state.label());
                let action = row.and_then(|row| row.action);
                let label = action.map_or(
                    if row.is_some() {
                        "New session"
                    } else {
                        "Set up"
                    },
                    |action| action.label(),
                );
                panel = panel.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex_basis(t.layout.card_min_width)
                                .whitespace_normal()
                                .child(format!("{} · {state}", provider.label())),
                        )
                        .child(
                            design::button(format!("code-connect-{id}"), label, cx)
                                .accessibility_label(format!("{label} · {}", provider.label()))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if crate::remote_control_view::is_remote_input(cx) {
                                        return;
                                    }
                                    view.terminals.settings = false;
                                    view.show_new_agent(window, cx);
                                    view.choose_new_agent_helper(id);
                                    if let Some(action) = action {
                                        view.helper_action(engine, action, cx);
                                    }
                                })),
                        ),
                );
            }
        }
        Some(panel.into_any_element())
    }

    pub(super) fn external_details(
        &self,
        agent: &Agent,
        snapshot: &Snapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut body = v_flex().w_full().min_w_0().gap(t.space.small);
        if let Some(worktree) = &agent.worktree_root
            && worktree != &agent.folder
        {
            body = body.child(caption(format!("Worktree · {}", visible(worktree)), cx));
        }
        if let Some(session) = &agent.session_id {
            body = body.child(caption(format!("Session · {}", visible(session)), cx));
        }
        if agent.saved {
            return body.child(caption("Saved session", cx)).into_any_element();
        }
        if agent.approvals.is_empty() && needs_input(agent) {
            body = body.child(caption(
                format!(
                    "{} is waiting for your reply in its own app.",
                    agent.provider.label()
                ),
                cx,
            ));
        }
        if agent.can_receive_request() {
            if let Some(tty) = &agent.terminal {
                body = body.child(caption(
                    format!("Source · {} · Process {}", visible(tty), agent.pid),
                    cx,
                ));
            }
            if !needs_input(agent) {
                let help = match snapshot
                    .terminal
                    .setup
                    .iter()
                    .find(|s| s.provider == agent.provider)
                {
                    Some(_) if agent.connected => "Connected · No requests waiting",
                    Some(s) if s.enabled => {
                        "Approvals enabled. Trust the connection in the helper if asked."
                    }
                    Some(_) => "Use Connections to review future requests here.",
                    None => "This helper manages approvals in its own app.",
                };
                body = body.child(caption(help, cx));
            }
        }
        for step in &agent.approvals {
            body = body.child(self.terminal_step(agent, step, cx));
        }
        body.into_any_element()
    }

    fn terminal_step(&self, agent: &Agent, step: &Approval, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let tool = visible(&step.tool);
        let detail = visible(&step.detail);
        let mut panel = v_flex()
            .id(gpui_kit::SharedString::from(format!(
                "code-private-approval-{}",
                step.id
            )))
            .test_support()
            .role(Role::Group)
            .aria_label("Terminal approval")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .w_full()
                    .whitespace_normal()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(format!("Allow {tool}?")),
            )
            .child(
                div()
                    .id(gpui_kit::SharedString::from(format!(
                        "code-terminal-detail-{}",
                        step.id
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(detail.to_string())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(detail.to_string()),
            );
        if detail != step.detail || tool != step.tool {
            panel = panel.child(caption(HIDDEN, cx));
        }
        if self.terminals.sent.contains(&step.id) {
            return panel
                .child(caption("Sending your answer…", cx))
                .into_any_element();
        }
        let mut choices = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .flex_shrink_0()
            .gap(t.space.small);
        for (allow, verb, label) in [(true, "allow", "Allow once"), (false, "deny", "Decline")] {
            let id = agent.id.clone();
            let request = step.id.clone();
            choices = choices.child(
                design::button(format!("code-terminal-{verb}-{request}"), label, cx)
                    .accessibility_label(format!(
                        "{label} · {tool} · {}",
                        if agent.pid == 0 {
                            agent.provider.label().to_owned()
                        } else {
                            format!("{} process {}", agent.provider.label(), agent.pid)
                        }
                    ))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !crate::remote_control_view::is_remote_input(cx)
                            && view.terminals.open.as_ref() == Some(&id)
                            && view.shell.upgrade().is_some_and(|shell| {
                                shell
                                    .read(cx)
                                    .state
                                    .code
                                    .board
                                    .terminal
                                    .waiting(&id, &request)
                            })
                            && view.terminals.sent.insert(request.clone())
                        {
                            let command = CodeCommand::TerminalDecision {
                                agent: id.clone(),
                                request: request.clone(),
                                allow,
                            };
                            if let Err(error) =
                                cx.global::<RuntimeClient>().0.send(Command::Code(command))
                            {
                                view.terminals.sent.remove(&request);
                                view.notice = Some(error.to_string());
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        panel.child(choices).into_any_element()
    }
}
