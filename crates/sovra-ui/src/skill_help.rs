//! In-chat help is transient. It never becomes a saved turn or model context.
use gpui_kit::component::{Sizable as _, button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::{
    Command, NavTab,
    skills::{ConnectorId, ConnectorSetup, Skill, SkillAction, SkillKind},
};

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, TextRole},
    shell::Shell,
};

impl Shell {
    pub(crate) fn show_skill_help(&mut self, name: String, cx: &mut Context<Self>) {
        if !self.state.showing_chat() {
            self.select_tab(NavTab::Chat, cx);
        }
        self.skill_menu.help = Some(name);
        cx.notify();
    }

    /// Starts installing or connecting an allowlisted built-in connector right
    /// inside Chat, leaving the user on the AG-UI progress card.
    pub(crate) fn start_connector_install(&mut self, id: ConnectorId, cx: &mut Context<Self>) {
        let command = match id {
            ConnectorId::Chrome => {
                Command::Chrome(sovra_core::chrome_helper::ChromeCommand::Prepare)
            }
            ConnectorId::Supabase | ConnectorId::RaspberryPi => {
                let Some(plugin) = id.official_plugin() else {
                    return;
                };
                Command::Plugins(sovra_core::plugins::PluginCommand::InstallOfficial {
                    id: plugin.id(),
                })
            }
            ConnectorId::Google => Command::Google(sovra_core::google::GoogleCommand::Connect),
            ConnectorId::Microsoft => {
                Command::Microsoft(sovra_core::microsoft::MicrosoftCommand::Connect)
            }
            ConnectorId::GitHub => Command::GitHub(sovra_core::github::GitHubCommand::Connect),
            ConnectorId::NotebookLm => {
                Command::NotebookLm(sovra_core::notebooklm::NotebookLmCommand::Connect)
            }
            ConnectorId::Storage | ConnectorId::Messaging | ConnectorId::Voice => return,
        };
        if !self.skill_menu.connector_installing.insert(id) {
            return;
        }
        self.skill_menu.connector_errors.remove(&id);
        if cx.global::<RuntimeClient>().0.send(command).is_err() {
            self.skill_menu.connector_installing.remove(&id);
            self.skill_menu
                .connector_errors
                .insert(id, "Could not start setup. Try again.".into());
        } else if id == ConnectorId::Chrome {
            self.plugins.begin_chrome_install();
        }
        cx.notify();
    }

    pub(crate) fn open_connector_fallback(
        &mut self,
        id: ConnectorId,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        self.skill_menu.help = None;
        match id {
            ConnectorId::Voice
            | ConnectorId::Chrome
            | ConnectorId::Supabase
            | ConnectorId::RaspberryPi => {
                self.show_connector_plugin(id, window, cx);
            }
            ConnectorId::Google
            | ConnectorId::Microsoft
            | ConnectorId::GitHub
            | ConnectorId::NotebookLm
            | ConnectorId::Messaging
            | ConnectorId::Storage => self.select_tab(NavTab::Connections, cx),
        }
    }

    pub(crate) fn live_connector_setup(
        &self,
        skill: &Skill,
        cx: &gpui_kit::App,
    ) -> Option<ConnectorSetup> {
        let id = skill.required_connector()?;
        let installing = self.skill_menu.connector_installing.contains(&id);
        let error = self
            .skill_menu
            .connector_errors
            .get(&id)
            .map(String::as_str);
        let models = self.models().read(cx);
        let mut setup = match id {
            ConnectorId::Chrome => ConnectorSetup::from_chrome_status(
                &skill.name,
                self.plugins.chrome_status.as_ref(),
                installing || self.plugins.chrome_installing,
                error,
            ),
            ConnectorId::Google => {
                ConnectorSetup::from_google_state(&skill.name, &models.google.state, error)
            }
            ConnectorId::Microsoft => {
                ConnectorSetup::from_microsoft_state(&skill.name, &models.microsoft.state, error)
            }
            ConnectorId::GitHub => {
                ConnectorSetup::from_github_state(&skill.name, &models.github.state, error)
            }
            ConnectorId::NotebookLm => {
                ConnectorSetup::from_notebooklm_state(&skill.name, &models.notebooklm.state, error)
            }
            ConnectorId::Supabase | ConnectorId::RaspberryPi => ConnectorSetup::from_plugin_state(
                id,
                &skill.name,
                &self.plugins.state.library,
                installing,
                error,
            ),
            ConnectorId::Messaging => {
                let wa = matches!(
                    models.connections.whatsapp,
                    sovra_core::connections::WhatsAppStatus::Connected { .. }
                );
                let tg = matches!(
                    models.connections.telegram,
                    sovra_core::connections::TelegramStatus::Connected { .. }
                );
                ConnectorSetup::from_messaging_status(&skill.name, wa, tg)
            }
            ConnectorId::Storage => {
                ConnectorSetup::from_storage(&skill.name, models.storage.places.len())
            }
            ConnectorId::Voice => ConnectorSetup::from_voice(&skill.name, self.voice.state.ready()),
        };
        if installing && setup.phase == sovra_core::skills::ConnectorPhase::NotConnected {
            setup.phase = sovra_core::skills::ConnectorPhase::Installing;
        }
        Some(setup)
    }
}

const fn primary_action_label(action: SkillAction) -> &'static str {
    match action {
        SkillAction::Groups(_) => "Open Groups",
        SkillAction::NewChat => "Start fresh chat",
        SkillAction::ChatGroup => "Choose for this chat",
        SkillAction::Models => "Open Models",
        SkillAction::Connections | SkillAction::ConnectService => "Open Connections",
        SkillAction::Plugins | SkillAction::InstallPlugin => "Open Plugins",
        SkillAction::Settings | SkillAction::Closing | SkillAction::ReportBug => "Open Settings",
        SkillAction::Help => "Browse all skills",
        SkillAction::Schedules => "Open Schedules",
        SkillAction::Workflows => "Open Workflows",
        SkillAction::Skills => "Open Skills",
        SkillAction::Agents => "Open your chat AI",
        SkillAction::Artifacts => "Open Artifacts",
        SkillAction::Knowledge | SkillAction::ExploreKnowledge => "Open Knowledge",
        SkillAction::AboutYou => "Open About you",
        SkillAction::Training => "Open Training",
        SkillAction::Code => "Open Code",
        SkillAction::CodeAgents => "Open Sessions",
        SkillAction::CodeCockpit => "Open the Cockpit",
        SkillAction::CodeGit => "Open Git",
        SkillAction::CodeTerminal => "Open terminal",
        SkillAction::CodeLive => "See it running",
        SkillAction::CodeCarryOn => "Carry on",
        SkillAction::CodeNewAgent => "New session",
        SkillAction::CodeTellAgents => "Message several sessions",
        SkillAction::Notifications | SkillAction::Updates => "Open Notifications",
        SkillAction::TeamChat => "Start team chat",
        SkillAction::ListMcpServers => "Show MCP servers",
        SkillAction::AdvancedSignIn => "Open sign-in",
        SkillAction::LockSovra => "Lock Sovra",
        SkillAction::SecuritySettings => "Open Account & security",
        SkillAction::RemoteControl => "Open phone pairing",
        SkillAction::Dictate => "Start recording",
        SkillAction::ReadAloud => "Read aloud",
        SkillAction::InstallChromePlugin => "Install Chrome helper",
        SkillAction::Meetings => "Open Meetings",
        SkillAction::Projects => "Open Projects",
        SkillAction::ProjectNote => "Write a note",
        SkillAction::ProjectTask => "Write a task",
        SkillAction::ProjectMeeting => "Name a meeting",
        SkillAction::ProjectGuide => "Show project commands",
        SkillAction::ProjectRecord => "Review recording options",
        SkillAction::Decisions => "Open Decisions",
        SkillAction::Records(_) => "Open Records",
        SkillAction::LocalStorage => "Open local storage",
        SkillAction::LocalSupabase => "Start local database",
        SkillAction::RaspberryPi => "Open Raspberry Pi",
        SkillAction::BrowseWeb => "Open web helper",
        SkillAction::AddFiles => "Attach files",
        SkillAction::IndexFolder => "Connect folder",
        SkillAction::InstallPhone(_) => "Install phone app",
        SkillAction::DiscoverPatterns => "Find patterns",
        SkillAction::ConfirmHelper => "Add helper",
        SkillAction::TryHelperFirst => "Compare helpers",
        SkillAction::LabelTeaching => "Check readiness",
        SkillAction::Say => "Speak message",
        SkillAction::SaySettings => "Open speech settings",
        SkillAction::CodeGoal
        | SkillAction::CodeHelper
        | SkillAction::CodeInit
        | SkillAction::CodeReview
        | SkillAction::CodeAgent
        | SkillAction::CodeFork
        | SkillAction::CodeBringIn
        | SkillAction::CodeUpdateCopy
        | SkillAction::CodeSave => "Open in Code",
    }
}

pub(crate) fn render(
    shell: &Shell,
    skill: &Skill,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let groups = skill.name == "groups";
    let title = skill.friendly_card_copy().friendly_title;
    let connector = shell.live_connector_setup(skill, cx);
    let panel = v_flex()
        .id("chat-skill-help")
        .role(Role::Group)
        .aria_label(format!("Help with {title}"))
        .test_support()
        .w_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .items_center()
        .py(t.space.small);
    let show_use_skill =
        skill.enabled && (skill.placeholder().is_some() || skill.kind == SkillKind::Procedure);
    let open_action = if !groups
        && skill.enabled
        && let SkillKind::Action(action) = skill.kind
        && connector.as_ref().is_none_or(|c| c.ready)
    {
        let label = if shell.state.showing_chat() && shell.state.chat_project().is_some() {
            match action {
                SkillAction::TeamChat => "Choose project agents",
                SkillAction::IndexFolder => "Add folder to project",
                SkillAction::Artifacts => "Open saved work",
                _ => primary_action_label(action),
            }
        } else {
            primary_action_label(action)
        };
        Some((action, label))
    } else {
        None
    };
    let mut header_actions = h_flex().min_w_0().flex_wrap().gap(t.space.compact);
    if show_use_skill {
        let skill_name = skill.name.clone();
        header_actions = header_actions.child(
            design::primary_button("help-use-skill", "Use skill", cx)
                .small()
                .accessibility_label("Use skill")
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.skill_menu.help = None;
                    shell.stage_skill(&skill_name, "", window, cx);
                })),
        );
    }
    if let Some((action, label)) = open_action {
        let open_button = if show_use_skill {
            design::button("help-open-action", label, cx)
        } else {
            design::primary_button("help-open-action", label, cx)
        };
        header_actions =
            header_actions.child(open_button.small().accessibility_label(label).on_click(
                cx.listener(move |shell, _, window, cx| {
                    shell.skill_menu.help = None;
                    shell.press_skill_action(action, "", window, cx);
                }),
            ));
    }
    header_actions = header_actions.child(
        design::button("close-skill-help", "Close", cx)
            .ghost()
            .small()
            .accessibility_label("Close skill help")
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.skill_menu.help = None;
                shell.return_to_message_box(window, cx);
                cx.notify();
            })),
    );
    let mut content = v_flex()
        .w_full()
        .max_w(t.chat.column_width)
        .min_w_0()
        .flex_shrink_0()
        .gap(t.space.small)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.compact)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(title),
                )
                .child(header_actions),
        );

    if groups && skill.enabled {
        let summary = shell.groups(cx).chat_summary();
        content = content.child(
            v_flex()
                .w_full()
                .gap(t.space.small)
                // Flat, with the radius of a card in the conversation.
                .bg(t.subtle)
                .rounded(t.radius.input)
                .p(t.cockpit.inset)
                .child(
                    div()
                        .id("chat-group-names")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(summary.clone())
                        .sovra_text(TextRole::Body, cx)
                        .child(summary),
                )
                .child(
                    design::primary_button("help-open-groups", "Open Groups", cx)
                        .accessibility_label("Open Sovra Groups")
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.skill_menu.help = None;
                            shell.select_tab(NavTab::Groups, cx);
                        })),
                ),
        );
    }

    if let Some(setup) = connector.as_ref() {
        content = content.child(crate::agui_widgets::render_connector_setup_card(
            setup, 0, cx,
        ));
    }

    let highlights = skill.highlights();
    let mut summary_card = v_flex()
        .id("skill-help-highlights")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .bg(t.matte)
        .rounded(t.radius.input)
        .p(t.cockpit.inset)
        .child(
            div()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(skill.help()),
        );
    if !highlights.is_empty() {
        let mut list = v_flex().w_full().min_w_0().gap(t.space.compact);
        for item in highlights {
            list = list.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .flex_shrink_0()
                            .sovra_text(TextRole::Body, cx)
                            .text_color(t.text_secondary)
                            .child("•"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(item),
                    ),
            );
        }
        summary_card = summary_card.child(list);
    }
    content = content.child(summary_card);

    if !skill.enabled {
        return panel.child(
            content.child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("This skill is off. Turn it on in Skills to use it."),
            ),
        );
    }

    let capabilities = skill.capabilities();
    for (index, cap) in capabilities.into_iter().enumerate() {
        if shell.skills.resolve(&cap.draft).ok().flatten().is_none() {
            continue;
        }
        let draft = cap.draft;
        let label = cap.label;
        let detail = cap.detail;
        content = content.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                // One thing the skill can do: the shape of a choice on a card.
                .bg(t.matte)
                .rounded(t.cockpit.row_radius)
                .py(t.cockpit.gap)
                .px(t.cockpit.inset)
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .gap(t.space.hair)
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Detail, cx)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Small, cx)
                                .text_color(t.text_secondary)
                                .child(detail),
                        ),
                )
                .child(
                    design::button(("skill-help-example", index), "Open", cx)
                        .small()
                        .accessibility_label(format!("Open — {label}"))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.skill_menu.help = None;
                            if let Ok(Some(invocation)) = shell.skills.resolve(&draft)
                                && let SkillKind::Action(action) = invocation.skill.kind
                            {
                                let args = invocation.arguments.to_owned();
                                shell.press_skill_action(action, &args, window, cx);
                            } else {
                                let mut staged = draft.clone();
                                if !staged.contains(char::is_whitespace) {
                                    staged.push(' ');
                                }
                                shell.offer_words(&staged, window, cx);
                                shell.return_to_message_box(window, cx);
                            }
                        })),
                ),
        );
    }
    panel.child(content)
}
