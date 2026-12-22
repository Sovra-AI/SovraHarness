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
    pub(super) dashboard: Option<String>,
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

pub(super) fn waiting(terminal: &Terminals) -> usize {
    terminal
        .agents
        .iter()
        .filter(|agent| !agent.approvals.is_empty())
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

/// A detected process does not imply a provider can attach to it.
fn dashboard_help(agent: &Agent) -> String {
    let audience = match agent.provider {
        Provider::Claude if agent.claude_job.is_some() => {
            return "Open this Claude background job to continue working with it.".into();
        }
        Provider::Claude => {
            "Claude lists background jobs. Use the original terminal for foreground sessions."
        }
        Provider::Codex => "Codex lists sessions that share its background service.",
        Provider::Grok => "Grok may leave out sessions started separately.",
        Provider::Antigravity => {
            "Only shared sessions are interactive. Use the original terminal to work with a standalone session."
        }
        Provider::Gemini | Provider::OpenCode => return String::new(),
    };
    format!("{audience} The list can include other projects. Check the session before acting.")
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
        let mut title = if let Some(tty) = &agent.terminal {
            format!("{provider} · Terminal {}", visible(tty))
        } else {
            format!("{provider} · Terminal · Process {}", agent.pid)
        };
        if let Some(branch) = &agent.branch {
            title.push_str(" · ");
            title.push_str(&visible(branch));
        }
        let status = match agent.approvals.len() {
            0 if agent.connected => "Connected".to_owned(),
            0 if agent.claude_job.is_some() => "Background job".to_owned(),
            0 if agent.provider.dashboard().is_some() => "Session list available".to_owned(),
            0 => "Answer in terminal".to_owned(),
            1 => "Review a request".to_owned(),
            n => format!("Review {n} requests"),
        };
        Self {
            id: agent.id.clone(),
            title,
            status,
            waiting: !agent.approvals.is_empty(),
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
                IconName::SquareTerminal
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
        self.enter_agents(cx);
        self.terminals.open = Some(id.to_owned());
        self.terminals.reveal = Some(id.to_owned());
        self.terminals.settings = false;
        self.terminals.confirm = None;
    }

    pub(super) fn terminal_tools(
        &self,
        snapshot: &Snapshot,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if snapshot.terminal.agents.is_empty()
            && snapshot.terminal.setup.is_empty()
            && snapshot.terminal.message.is_none()
        {
            return None;
        }
        let t = design::tokens(cx);
        Some(
            h_flex()
                .gap(t.space.compact)
                .flex_wrap()
                .min_w_0()
                .child(
                    design::button("code-terminal-settings", "Terminals", cx)
                        .icon(IconName::SquareTerminal)
                        .ghost()
                        .tooltip("Manage approvals for helpers running in a terminal")
                        .selected(self.terminals.settings)
                        .toggled(self.terminals.settings)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.terminals.settings = !view.terminals.settings;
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
                .into_any_element(),
        )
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
        panel = panel
            .child(div().sovra_text(TextRole::SectionTitle, cx).child("Terminal approvals"))
            .child(caption(
                "Sovra looks for helpers in your open projects. Keep using the original terminal for messages and any requests that don’t appear here.",
                cx,
            ));
        if terminal.setup.is_empty() {
            panel = panel.child(caption("No terminal connections are available here.", cx));
        }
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
                    "Disconnect {name}? This removes Sovra’s connection from your {name} settings. Answer new requests in the terminal."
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
        Some(panel.into_any_element())
    }

    pub(super) fn terminal_card(
        &self,
        agent: &Agent,
        snapshot: &Snapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let row = Row::new(agent);
        let id = row.id;
        let open = self.terminals.open.as_ref() == Some(&id);
        let mut subtitle = row.status;
        if matches!(snapshot.here, Some(agents::Here::All)) {
            subtitle.push_str(" · ");
            subtitle.push_str(&visible(&agent.project));
        }
        if let Some(activity) = &agent.activity {
            subtitle.push_str(" · ");
            subtitle.push_str(&visible(activity));
        }
        let label = format!(
            "{} {}. {subtitle}",
            if open {
                "Hide details for"
            } else {
                "Show details for"
            },
            row.title
        );
        let mut card = v_flex()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .flex_shrink_0()
            .gap(t.space.small)
            .sovra_surface(Surface::Matte, cx)
            .rounded(t.radius.card)
            .child(
                design::button(format!("code-terminal-row-{id}"), "", cx)
                    .ghost()
                    .w_full()
                    .h_auto()
                    .min_w_0()
                    .p(t.space.medium)
                    .toggled(open)
                    .selected(open)
                    .accessibility_label(label.clone())
                    .tooltip(label)
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(t.space.small)
                            .child(if row.waiting {
                                Icon::new(IconName::BellRing).text_color(cx.theme().warning)
                            } else {
                                Icon::new(IconName::SquareTerminal)
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .gap(t.space.compact)
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .sovra_text(TextRole::Body, cx)
                                            .child(row.title),
                                    )
                                    .child(caption(subtitle, cx).truncate()),
                            )
                            .child(
                                Icon::new(if open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .small(),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.terminals.open = (!open).then(|| id.clone());
                        cx.notify();
                    })),
            );
        if open {
            let mut body = v_flex()
                .w_full()
                .min_w_0()
                .px(t.space.medium)
                .pb(t.space.medium)
                .gap(t.space.small)
                .child(caption(visible(&agent.folder).into_owned(), cx));
            if agent.terminal.is_some() {
                body = body.child(caption(format!("Process {}", agent.pid), cx));
            }
            if agent.approvals.is_empty() {
                let settings = snapshot
                    .terminal
                    .setup
                    .iter()
                    .find(|s| s.provider == agent.provider);
                let help = if agent.connected {
                    "No requests are waiting here. Send messages in the original terminal."
                } else if settings.is_some_and(|s| s.enabled) {
                    "Answer here when a request appears. If requests only appear in the terminal, check that you trust the connection or restart the helper."
                } else if settings.is_some() {
                    "Answer in the terminal. Choose Terminals above to connect future approval requests."
                } else {
                    "Answer in the original terminal. This helper can’t send approval requests here."
                };
                body = body.child(caption(help, cx));
            }
            for step in &agent.approvals {
                body = body.child(self.terminal_step(agent, step, cx));
            }
            if let Some(label) = agent.provider.dashboard() {
                let id = agent.id.clone();
                body = body.child(caption(dashboard_help(agent), cx)).child(
                    h_flex().w_full().min_w_0().child(
                        design::button(format!("code-dashboard-open-{id}"), label, cx)
                            .icon(IconName::SquareTerminal)
                            .accessibility_label(format!("{label} for process {}", agent.pid))
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.launch_dashboard(&id, cx)),
                            ),
                    ),
                );
            }
            card = card.child(body);
        }
        card.into_any_element()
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
                        "{label} · {tool} · {} process {}",
                        agent.provider.label(),
                        agent.pid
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

impl CodeView {
    fn launch_dashboard(&mut self, id: &str, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) || self.terminals.dashboard.is_some() {
            return;
        }
        let (cols, rows) = self.provider_size();
        let command = CodeCommand::TerminalDashboard {
            agent: id.into(),
            cols,
            rows,
        };
        match cx.global::<RuntimeClient>().0.send(Command::Code(command)) {
            Ok(()) => {
                self.terminals.dashboard = Some(id.into());
                Self::focus_provider_console(id.into(), cx);
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn close_dashboard(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.terminals.dashboard.take() {
            self.close_provider_console(&id, cx);
        }
    }

    pub(super) fn provider_dashboard(
        &mut self,
        agent: &Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let name = Row::new(agent).title;
        let state = self.shell.upgrade().and_then(|shell| {
            let consoles = &shell.read(cx).state.code.consoles;
            let screen = consoles
                .get(&agent.id)?
                .get(&sovra_core::code::console::FIRST)?;
            Some(screen.ended.clone().filter(|_| screen.rows.is_empty()))
        });
        let console = match state {
            Some(None) => self.provider_console(&agent.id, usize::MAX, window, cx),
            status => {
                let message = status
                    .flatten()
                    .unwrap_or_else(|| format!("Opening {}…", agent.provider.label()));
                vec![
                    div()
                        .id("code-dashboard-status")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(message.clone())
                        .w_full()
                        .whitespace_normal()
                        .child(message)
                        .into_any_element(),
                ]
            }
        };
        v_flex()
            .id("code-provider-dashboard")
            .test_support()
            .role(Role::Group)
            .aria_label(name.clone())
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p(t.space.small)
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        design::button("code-dashboard-close", "Back to agents", cx)
                            .accessibility_label("Close the helper’s view and return to agents")
                            .on_click(cx.listener(|view, _, _, cx| {
                                if !crate::remote_control_view::is_remote_input(cx) {
                                    view.close_dashboard(cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(name),
                    ),
            )
            .children(console)
            .into_any_element()
    }
}
