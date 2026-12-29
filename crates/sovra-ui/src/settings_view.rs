//! Settings and AI setup: appearance, `OpenRouter` key management with
//! visible active-key preview, guided Ollama & OpenAI-compatible URL setup, and explained
//! Agentic AI settings (always-on context, reply style, memory, tools, and guardrails).

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, Theme, ThemeMode,
    button::ButtonVariants as _, checkbox::Checkbox, h_flex, input::Input, v_flex,
};
use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::models::{
    AgentSettings, Appearance, Authentication, ChromeKey, CredentialChange, InterfaceScale,
    ModelCommand, ProviderKind, ResponseStyle, UiLanguage, world_languages,
};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::model_connection_editor::{ConnectionForm, back_button, credential_status, field};
use crate::models_view::{ModelsView, caption, pill};

const CONTEXT_STARTERS: [(&str, &str); 3] = [
    (
        "Explain simply (no jargon)",
        "Please explain everything in plain, everyday English without technical jargon. Use simple, relatable examples.",
    ),
    (
        "Short bullet points",
        "Keep answers short, warm, and organized into easy-to-read bullet points.",
    ),
    (
        "Step-by-step helper",
        "When helping me do something on my computer, guide me patiently one small numbered step at a time.",
    ),
];

pub(crate) fn settings_section(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    cx: &App,
) -> impl gpui_kit::ParentElement + IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .test_support()
        .w_full()
        .p(t.space.medium)
        .gap(t.space.small)
        .sovra_surface(Surface::Matte, cx)
        .child({
            let mut title_el = div()
                .id(format!("{id}-title"))
                .test_support()
                .aria_label(title)
                .sovra_text(TextRole::SectionTitle, cx);
            if design::is_rtl(cx) {
                title_el = title_el.text_right();
            }
            title_el.child(title)
        })
        .child(
            caption(description, cx)
                .id(format!("{id}-description"))
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(description),
        )
}

impl ModelsView {
    /// Which version this is, whether a newer one is out, and the two buttons a
    /// person needs: look now, and restart into a downloaded version.
    fn render_updates_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use sovra_core::updates::{UpdateCommand, UpdateStatus};
        let state = &self.updates;
        let send = |command: UpdateCommand| {
            move |_: &mut Self, _: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                if command == UpdateCommand::Install {
                    crate::leaving::request_update(cx);
                    return;
                }
                let _ = cx
                    .global::<crate::RuntimeClient>()
                    .0
                    .send(sovra_core::Command::Updates(command.clone()));
            }
        };
        let busy = matches!(
            state.status,
            UpdateStatus::Checking
                | UpdateStatus::Downloading { .. }
                | UpdateStatus::Installing { .. }
        );
        let mut buttons = h_flex().flex_wrap().gap(design::tokens(cx).space.small);
        if let Some(version) = state.ready_version() {
            buttons = buttons.child(
                design::primary_button(
                    "settings-install-update",
                    format!("Restart to update to {version}"),
                    cx,
                )
                .small()
                .on_click(cx.listener(send(UpdateCommand::Install))),
            );
        }
        let unavailable = matches!(state.status, UpdateStatus::Unavailable { .. });
        if !unavailable {
            buttons = buttons.child(
                design::button("settings-check-updates", "Check for updates", cx)
                    .small()
                    .loading(busy)
                    .disabled(!state.can_check())
                    .on_click(cx.listener(send(UpdateCommand::CheckNow))),
            );
        }
        settings_section(
            "settings-updates",
            "Sovra version",
            "Sovra looks for new versions by itself. When one is released, the bell says so straight away, and one click installs it. Your chats and settings stay as they are.",
            cx,
        )
        .child(
            div()
                .id("settings-update-summary")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(state.summary())
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .child(state.summary()),
        )
        .child(buttons)
    }
}

impl ModelsView {
    /// What closing the window does, what is running now, and the way to end it all.
    fn render_closing_section(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let running = crate::window_host::residency(cx);
        let label = if running.stays() {
            "Stop everything and quit"
        } else {
            "Quit Sovra"
        };
        settings_section(
            "settings-closing",
            "When you close Sovra",
            "If sessions are working, or something else is running, only the window closes and the work carries on. Open Sovra again to see it. If nothing is running, Sovra quits. A crash, an update, or signing out of the computer, restarting it or turning it off stops your sessions.",
            cx,
        )
        .child(
            div()
                .id("settings-running-now")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(running.sentence())
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .child(running.sentence()),
        )
        .child(
            h_flex().child(
                design::button("settings-stop-and-quit", label, cx)
                    .small()
                    .on_click(|_, _, cx| crate::leaving::request_quit(cx)),
            ),
        )
    }
}

pub(crate) fn settings_page(content: gpui_kit::AnyElement, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("sovra-settings-view")
        .test_support()
        .size_full()
        .min_w_0()
        .min_h_0()
        .p(t.space.large)
        .child(
            v_flex()
                .id("settings-sections")
                .test_support()
                .role(gpui_kit::Role::ScrollView)
                .aria_label("Settings")
                .w_full()
                .flex_1()
                .min_h_0()
                .items_center()
                .overflow_y_scroll()
                .child(content),
        )
}

impl ModelsView {
    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if self.remote_only {
            return self.render_remote_page(cx).into_any_element();
        }
        let t = design::tokens(cx);
        if self.security_open {
            let page = v_flex()
                .w_full()
                .max_w(t.layout.reading_width)
                .min_w_0()
                .mx_auto()
                .flex_shrink_0()
                .gap(t.space.small)
                .child(
                    design::button("settings-security-back", "Back to Settings", cx)
                        .icon(IconName::ArrowLeft)
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.security_open = false;
                            cx.notify();
                        })),
                )
                .child(self.security_settings.clone());
            return settings_page(page.into_any_element(), cx).into_any_element();
        }
        if self.closing_open {
            let page = v_flex()
                .w_full()
                .max_w(t.layout.reading_width)
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.small)
                .child(
                    design::button("settings-closing-back", "Back to Settings", cx)
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.closing_open = false;
                            cx.notify();
                        })),
                )
                .child(Self::render_closing_section(cx));
            return settings_page(page.into_any_element(), cx).into_any_element();
        }
        if self.bug_reports_open {
            let mut page = v_flex()
                .w_full()
                .max_w(t.layout.reading_width)
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.small)
                .child(
                    design::button("settings-bug-reports-back", "Back to Settings", cx)
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.bug_reports_open = false;
                            cx.notify();
                        })),
                );
            if let Some(notice) = &self.state.notice {
                page = page.child(
                    caption(notice.clone(), cx)
                        .id("settings-notice")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(notice.clone()),
                );
            }
            page = page.child(self.render_bug_reports(cx));
            return settings_page(page.into_any_element(), cx).into_any_element();
        }
        let mut page = v_flex()
            .id("settings-column")
            .test_support()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .mx_auto()
            .flex_shrink_0()
            .gap(t.space.large)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child({
                        let title = design::chrome(cx, ChromeKey::SettingsTitle);
                        design::page_header(
                            title,
                            design::chrome(cx, ChromeKey::SettingsSubtitle),
                            cx,
                        )
                        .id("settings-page-title")
                        .test_support()
                        .aria_label(title)
                    })
                    .child(
                        design::button("settings-open-security", "Account & security", cx)
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.security_open = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("settings-this-computer", "This computer", cx)
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.remote_only = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button(
                            "settings-restart-tour",
                            design::chrome(cx, ChromeKey::SettingsTour),
                            cx,
                        )
                        .small()
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(crate::models_view::StartSystemTour);
                        })),
                    ),
            );
        if let Some(error) = &self.state.error {
            page = page.child(
                caption(error.clone(), cx)
                    .id("settings-error")
                    .test_support()
                    .role(gpui_kit::Role::Alert)
                    .aria_label(error.clone())
                    .text_color(cx.theme().danger),
            );
        } else if let Some(notice) = &self.state.notice {
            page = page.child(
                caption(notice.clone(), cx)
                    .id("settings-notice")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(notice.clone()),
            );
        }
        settings_page(
            page.child(
                v_flex()
                    .w_full()
                    .gap(t.space.small)
                    .child(Self::render_appearance_section(cx))
                    .child(
                        design::button("settings-open-bug-reports", "Bug reports", cx)
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.bug_reports_open = true;
                                cx.notify();
                            })),
                    )
                    .child(self.render_language_section(cx))
                    .child(Self::render_open_connections_section(cx))
                    .child(Self::render_open_groups_section(cx))
                    .child(self.render_development_section(cx))
                    .child(self.render_security_summary_section(cx))
                    .child(self.render_updates_section(cx))
                    .child(Self::render_closing_section(cx))
                    .child(self.render_always_context_section(cx))
                    .child(self.render_agent_behavior_section(cx))
                    .child(self.render_terminal_section(cx))
                    .child(self.server_settings.clone()),
            )
            .into_any_element(),
            cx,
        )
        .into_any_element()
    }

    fn render_bug_reports(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use gpui_kit::ClipboardItem;
        use gpui_kit::component::{WindowExt as _, notification::Notification};
        use sovra_core::bug_reports::BUG_FORM;
        use sovra_core::github::{GitHubCommand, GitHubState};

        let reports = &self.github.bug_reports;
        let connected = match &self.github.state {
            GitHubState::Connected(account) => Some(account),
            _ => None,
        };
        let send = |command: GitHubCommand| {
            cx.listener(
                move |view: &mut Self,
                      _: &gpui_kit::ClickEvent,
                      window: &mut Window,
                      cx: &mut Context<Self>| {
                    if crate::remote_control_view::is_remote_input(cx) {
                        let message = "Change this setting directly on your computer.";
                        view.state.notice = Some(message.into());
                        window.push_notification(Notification::info(message), cx);
                        cx.notify();
                        return;
                    }
                    let _ = cx
                        .global::<crate::RuntimeClient>()
                        .0
                        .send(sovra_core::Command::GitHub(command.clone()));
                },
            )
        };
        let toggle = send(GitHubCommand::SetAutomaticBugReports(!reports.automatic));
        let discard = send(GitHubCommand::DiscardBugReport);
        let mut panel = settings_section(
            "settings-bug-reports",
            "Bug reports",
            "Share an app version, platform and crash location with the Sovra team in a public GitHub issue. Automatic sending is off until you turn it on.",
            cx,
        );
        if reports.available {
            if let Some(account) = connected {
                let label = if reports.automatic {
                    "Turn off automatic reports"
                } else {
                    "Turn on automatic reports"
                };
                panel = panel
                    .child(caption(format!("Automatic reports post under @{} and may include the saved crash below.", account.login), cx))
                    .child(design::button("settings-automatic-bug-reports", label, cx).small().on_click(toggle));
            } else {
                panel = panel
                    .child(caption("Connect GitHub to turn on automatic reports.", cx))
                    .child(
                        design::button("settings-bug-report-connect", "Open GitHub connection", cx)
                            .small()
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(crate::models_view::OpenConnections {
                                    kind: Some(sovra_core::CatalogueKind::GitHub),
                                    keep_editor: false,
                                });
                            })),
                    );
            }
        }
        let mut actions = h_flex().flex_wrap().gap(design::tokens(cx).space.small);
        if let Some(report) = &reports.pending {
            let draft = report.draft_url();
            panel = panel.child(caption(format!("Saved crash: {}", report.details()), cx));
            actions = actions
                .child(
                    design::button(
                        "settings-review-crash-report",
                        "Review crash report on GitHub",
                        cx,
                    )
                    .small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if crate::remote_control_view::is_remote_input(cx) {
                            let message = "Change this setting directly on your computer.";
                            view.state.notice = Some(message.into());
                            window.push_notification(Notification::info(message), cx);
                            cx.notify();
                            return;
                        }
                        cx.open_url(&draft);
                    })),
                )
                .child(
                    design::button("settings-discard-crash-report", "Discard saved crash", cx)
                        .small()
                        .on_click(discard),
                );
        }
        if let Some(url) = reports.issue_url() {
            actions = actions.child(
                design::button(
                    "settings-view-crash-issue",
                    "View matching GitHub issue",
                    cx,
                )
                .small()
                .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }
        if let Some(notice) = reports.notice {
            panel = panel.child(caption(notice, cx));
        }
        panel.child(
            actions
                .child(
                    design::button("settings-report-bug", "Describe a problem on GitHub", cx)
                        .small()
                        .on_click(|_, window, cx| {
                            cx.open_url(BUG_FORM);
                            window.push_notification(
                                Notification::info("Check your browser for the GitHub bug form."),
                                cx,
                            );
                        }),
                )
                .child(
                    design::button("settings-copy-bug-report-link", "Copy report link", cx)
                        .small()
                        .ghost()
                        .on_click(|_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(BUG_FORM.into()));
                            window.push_notification(
                                Notification::success(
                                    "Report link copied. Paste it into your browser.",
                                ),
                                cx,
                            );
                        }),
                ),
        )
    }

    /// Groups moved to their own tab; Settings keeps a signpost for people who look here.
    fn render_open_groups_section(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        settings_section(
            "settings-groups",
            design::chrome(cx, ChromeKey::NavGroups),
            "Share notes, documents and helpers with your family or team. Groups has its own page now, with everything explained step by step.",
            cx,
        )
        .child(
            h_flex().child(
                design::primary_button("settings-open-groups", "Open Groups", cx).on_click(
                    cx.listener(|_, _, _, cx| cx.emit(crate::models_view::OpenGroups)),
                ),
            ),
        )
    }

    fn render_security_summary_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let encrypted = self.security_settings.read(cx).vault_enabled();
        let status = if encrypted { "Encryption on" } else { "Off" };
        let mut actions = h_flex().flex_wrap().gap(t.space.small).child(
            design::primary_button(
                "settings-open-security-card",
                "Manage account & encryption",
                cx,
            )
            .small()
            .on_click(cx.listener(|view, _, _, cx| {
                view.security_open = true;
                cx.notify();
            })),
        );
        if encrypted {
            actions = actions.child(
                design::button("settings-summary-lock-btn", "Lock Sovra", cx)
                    .small()
                    .on_click(cx.listener(|view, _, _, cx| {
                        crate::security_settings::SecuritySettings::trigger_lock(
                            &view.security_settings,
                            cx,
                        );
                    })),
            );
        }
        actions = actions.child(
            design::button("settings-sign-out-btn", "Sign out", cx)
                .small()
                .on_click(cx.listener(|view, _, _, cx| {
                    crate::security_settings::SecuritySettings::trigger_sign_out(
                        &view.security_settings,
                        cx,
                    );
                })),
        );
        settings_section(
            "settings-account-security-summary",
            "Account & security",
            "Manage your account, sign out, or lock your local data on this computer.",
            cx,
        )
        .child(
            caption(format!("Local data encryption: {status}"), cx)
                .id("settings-security-summary-status")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(status),
        )
        .child(actions)
    }

    fn render_open_connections_section(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        settings_section(
            "settings-open-connections",
            design::chrome(cx, ChromeKey::SettingsConnectionsTitle),
            design::chrome(cx, ChromeKey::SettingsConnectionsDesc),
            cx,
        )
        .child(
            design::primary_button(
                "settings-open-connections-btn",
                design::chrome(cx, ChromeKey::SettingsOpenConnections),
                cx,
            )
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(crate::models_view::OpenConnections {
                    kind: None,
                    keep_editor: false,
                });
            })),
        )
    }

    fn render_appearance_section(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let dark = cx.theme().is_dark();
        settings_section(
            "settings-appearance",
            design::chrome(cx, ChromeKey::SettingsAppearanceTitle),
            design::chrome(cx, ChromeKey::SettingsAppearanceDesc),
            cx,
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .children(
                    [
                        (
                            ThemeMode::Light,
                            design::chrome(cx, ChromeKey::SettingsLight),
                            design::chrome(cx, ChromeKey::SettingsLightA11y),
                        ),
                        (
                            ThemeMode::Dark,
                            design::chrome(cx, ChromeKey::SettingsDark),
                            design::chrome(cx, ChromeKey::SettingsDarkA11y),
                        ),
                    ]
                    .map(|(mode, label, a11y)| {
                        design::button(
                            match mode {
                                ThemeMode::Light => "settings-theme-light",
                                ThemeMode::Dark => "settings-theme-dark",
                            },
                            label,
                            cx,
                        )
                        .accessibility_label(a11y)
                        .selected(mode.is_dark() == dark)
                        .toggled(mode.is_dark() == dark)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            Theme::change(mode, None, cx);
                            view.send(
                                ModelCommand::SetAppearance {
                                    appearance: if mode.is_dark() {
                                        Appearance::Dark
                                    } else {
                                        Appearance::Light
                                    },
                                },
                                cx,
                            );
                        }))
                    }),
                ),
        )
        .child(Self::render_text_size(cx))
    }

    fn render_language_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let current = self.state.preferences.language.tag().to_owned();
        settings_section(
            "settings-language",
            design::chrome(cx, ChromeKey::SettingsLanguageTitle),
            design::chrome(cx, ChromeKey::SettingsLanguageDesc),
            cx,
        )
        .child(
            h_flex()
                .id("settings-language-choices")
                .test_support()
                .role(gpui_kit::Role::ScrollView)
                .aria_label("Languages")
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .max_h(t.layout.command_menu_height)
                .overflow_y_scroll()
                .children(world_languages().iter().copied().map(|info| {
                    let tag = info.tag;
                    let selected = current == tag;
                    design::button(
                        format!("settings-language-choice-{tag}"),
                        info.picker_label(),
                        cx,
                    )
                    .small()
                    .selected(selected)
                    .toggled(selected)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let language = UiLanguage::from_tag(tag);
                        design::set_ui_language(language.clone(), cx);
                        view.state.preferences.language = language.clone();
                        view.send(ModelCommand::SetLanguage { language }, cx);
                        cx.notify();
                    }))
                })),
        )
    }

    /// Interface size (zoom); the same levels as View → Zoom In/Out and ⌘=/⌘-/⌘0.
    fn render_text_size(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let scale = design::interface_scale(cx);
        h_flex()
            .id("settings-text-size")
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .child(
                div()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child(design::chrome(cx, ChromeKey::SettingsTextSize)),
            )
            .child(
                design::button("settings-text-smaller", "A−", cx)
                    .accessibility_label(design::chrome(cx, ChromeKey::SettingsTextSmaller))
                    .tooltip(design::chrome(cx, ChromeKey::SettingsTextSmaller))
                    .disabled(scale == InterfaceScale::SMALLEST)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        crate::app_menu::zoom(scale.smaller(), cx);
                    })),
            )
            .child(
                design::button("settings-text-reset", format!("{}%", scale.percent()), cx)
                    .accessibility_label(format!("Text size {}%, reset to 100%", scale.percent()))
                    .tooltip("Actual size (⌘0)")
                    .on_click(cx.listener(|_, _, _, cx| {
                        crate::app_menu::zoom(InterfaceScale::default(), cx);
                    })),
            )
            .child(
                design::button("settings-text-larger", "A+", cx)
                    .accessibility_label(design::chrome(cx, ChromeKey::SettingsTextLarger))
                    .tooltip(design::chrome(cx, ChromeKey::SettingsTextLarger))
                    .disabled(scale == InterfaceScale::LARGEST)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        crate::app_menu::zoom(scale.larger(), cx);
                    })),
            )
    }

    fn render_always_context_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let saved_context = self.state.preferences.agent_settings.always_context.trim();
        let status_label = if saved_context.is_empty() {
            "No standing instructions saved yet — Sovra will use its friendly default.".to_owned()
        } else {
            format!(
                "Active in every chat ({} characters saved)",
                saved_context.chars().count()
            )
        };
        settings_section(
            "settings-always-context",
            "Personal instructions",
            "Tell Sovra what to keep in mind in every chat: your work, preferences, or how you like answers.",
            cx,
        )
        .child(caption(status_label, cx))
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .children(
                    CONTEXT_STARTERS
                        .iter()
                        .enumerate()
                        .map(|(idx, (label, sample))| {
                            let text = (*sample).to_owned();
                            design::button(("settings-context-preset", idx), *label, cx)
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.always_context_input.update(cx, |input, cx| {
                                        input.set_value(text.clone(), window, cx);
                                    });
                                    cx.notify();
                                }))
                        }),
                ),
        )
        .child(
            Input::new(&self.always_context_input)
                .id("settings-always-context-input")
                .aria_label("Always-on context and custom instructions")
                .cleanable(true)
                .w_full(),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::primary_button("settings-save-context", "Save instructions", cx)
                        .on_click(cx.listener(|view, _, _, cx| {
                            let mut settings = view.state.preferences.agent_settings.clone();
                            view.always_context_input.read(cx).value().trim().clone_into(&mut settings.always_context);
                            view.save_agent_settings(settings, cx);
                        })),
                ),
        )
    }

    fn render_agent_behavior_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let current = &self.state.preferences.agent_settings;
        let style_desc = current.response_style.description();
        settings_section(
            "settings-agent-behavior",
            "Memory & tools",
            "Choose what Sovra can use to help you.",
            cx,
        )
        .child(
            v_flex()
                .gap(t.space.compact)
                .child(caption(
                    "Reply style",
                    cx,
                ))
                .child(
                    h_flex().flex_wrap().gap(t.space.compact).children(
                        ResponseStyle::ALL
                            .into_iter()
                            .enumerate()
                            .map(|(idx, style)| {
                                design::button(("settings-style-btn", idx), style.label(), cx)
                                    .small()
                                    .selected(current.response_style == style)
                                    .toggled(current.response_style == style)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        let mut next =
                                            view.state.preferences.agent_settings.clone();
                                        next.response_style = style;
                                        view.save_agent_settings(next, cx);
                                    }))
                            }),
                    ),
                )
                .child(caption(style_desc, cx)),
        )
        .child(
            v_flex()
                .gap(t.space.hair)
                .child(
                    Checkbox::new("settings-memory-toggle")
                        .cursor_pointer()
                        .label("Remember across conversations")
                        .checked(current.memory_enabled)
                        .on_click(cx.listener(|view, checked, _, cx| {
                            let mut next = view.state.preferences.agent_settings.clone();
                            next.memory_enabled = *checked;
                            view.save_agent_settings(next, cx);
                        })),
                )
                .child(caption(
                    "Your selected AI checks your messages for useful details, which are saved on this computer. Messages and earlier memories may be sent to that AI service. Turning this off stops new remembering and cancels pending work; saved history is kept.",
                    cx,
                )),
        )
        .child(
            v_flex()
                .gap(t.space.hair)
                .child(
                    Checkbox::new("settings-tools-toggle")
                        .cursor_pointer()
                        .label("Interactive answers")
                        .checked(current.tools_enabled)
                        .on_click(cx.listener(|view, checked, _, cx| {
                            let mut next = view.state.preferences.agent_settings.clone();
                            next.tools_enabled = *checked;
                            view.save_agent_settings(next, cx);
                        })),
                )
                .child(caption(
                    "Lets your AI create clickable buttons, progress checklists, and clean summary cards inside your conversation when helpful.",
                    cx,
                )),
        )
        .child(
            v_flex()
                .gap(t.space.hair)
                .child(
                    Checkbox::new("settings-web-search-toggle")
                        .cursor_pointer()
                        .label("Web search")
                        .checked(current.web_search_enabled)
                        .on_click(cx.listener(|view, checked, _, cx| {
                            let mut next = view.state.preferences.agent_settings.clone();
                            next.web_search_enabled = *checked;
                            view.save_agent_settings(next, cx);
                        })),
                )
                .child(caption(
                    "Lets compatible models search the internet when you ask about today's news, weather, or recent events.",
                    cx,
                )),
        )
        .child(
            v_flex()
                .gap(t.space.hair)
                .child(
                    Checkbox::new("settings-confirm-actions-toggle")
                        .cursor_pointer()
                        .label("Confirm important actions")
                        .checked(current.confirm_actions)
                        .on_click(cx.listener(|view, checked, _, cx| {
                            let mut next = view.state.preferences.agent_settings.clone();
                            next.confirm_actions = *checked;
                            view.save_agent_settings(next, cx);
                        })),
                )
                .child(caption(
                    "Keeps you in charge: Sovra will explain what it plans to do and ask for your go-ahead before making changes.",
                    cx,
                )),
        )
    }

    pub(crate) fn render_key_form(
        &self,
        form: &ConnectionForm,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let service = &form.original.name;
        let router = form.original.kind == ProviderKind::OpenRouter;
        let saved = form.original.has_credential;
        let has_key = saved || form.original.environment_credential;
        let has_draft = !form.key.read(cx).value().trim().is_empty();
        let saving = self.pending_save.is_some();
        let status = credential_status(&form.original);
        let active_preview = self.active_key_preview(&form.original).map_or_else(
            || format!("Active {service} key: None saved yet"),
            |preview| format!("Active {service} key: {preview}"),
        );
        let remove = form.original.clone();
        let mut steps = v_flex().gap(t.space.compact);
        if router && !has_key {
            steps = steps
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(caption(
                            "1. Go to openrouter.ai in your web browser and sign in (signing up is free).",
                            cx,
                        ))
                        .child(
                            design::button(
                                "openrouter-open-browser",
                                "Open openrouter.ai/keys in Browser ↗",
                                cx,
                            )
                            .small()
                            .on_click(|_, _, cx| cx.open_url("https://openrouter.ai/keys")),
                        ),
                )
                .child(caption(
                    "2. Click “Keys” in the menu and press “Create Key”.",
                    cx,
                ))
                .child(caption(
                    "3. Copy the key (it starts with “sk-or-”) and paste it in the key field.",
                    cx,
                ))
                .child(caption(
                    "4. Press “Save key” to finish.",
                    cx,
                ));
        }
        v_flex()
            .id(if router { "settings-key-form" } else { "provider-key-form" })
            .test_support()
            .role(gpui_kit::Role::ScrollView)
            .aria_label("API key setup")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .max_w(t.layout.reading_width)
            .gap(t.space.medium)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(format!("Your {service} API key")),
            )
            .child(caption(format!("This key will be used at {}", form.original.base_url), cx)
                .id("provider-key-destination").test_support().aria_label(form.original.base_url.clone()))
            .child(field(
                "connection-key",
                if router && !has_key { "Paste your OpenRouter key" } else if has_key { "Replace API key" } else { "Paste your API key" },
                &form.key,
                "Sovra stores the key on this computer.",
                cx,
            ))
            .child(
                div()
                    .id("settings-key-status")
                    .test_support()
                    .aria_label(status)
                    .sovra_surface(Surface::Subtle, cx)
                    .p(t.space.small)
                    .text_color(if has_key {
                        cx.theme().success
                    } else {
                        t.text_secondary
                    })
                    .child(status),
            )
            .child(
                div()
                    .id("settings-key-active-preview")
                    .test_support()
                    .aria_label(active_preview.clone())
                    .child(pill(active_preview, cx)),
            )
            .children((has_key && self.state.preferences.active.is_none()).then(|| {
                div()
                    .id("settings-key-next-step")
                    .test_support()
                    .sovra_text(TextRole::Body, cx)
                    .child("A key is already available. Next, pick the AI you want to chat with — free choices are listed first.")
            }))
            .child(
                h_flex()
                    .gap(t.space.small)
                    .flex_wrap()
                    .child(
                        design::primary_button(
                            "connection-save",
                            if saving {
                                "Saving…"
                            } else if saved {
                                "Replace key"
                            } else {
                                "Save key"
                            },
                            cx,
                        )
                        .disabled(saving || !has_draft)
                        .on_click(cx.listener(|view, _, _, cx| view.submit_connection(false, cx))),
                    )
                    .child(
                        design::button("connection-test", "Check key", cx)
                            .disabled(
                                self.state.busy
                                    || saving
                                    || (!saved
                                        && !form.original.environment_credential
                                        && !has_draft),
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.submit_connection(true, cx))),
                    )
                    .children(saved.then(|| {
                        design::button("settings-remove-key", "Remove key", cx)
                            .disabled(saving)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.last_saved_previews.remove(&remove.id);
                                view.pending_save = Some(remove.id.clone());
                                view.send(
                                    ModelCommand::SaveConnection {
                                        connection: remove.clone(),
                                        credential: CredentialChange::Remove,
                                    },
                                    cx,
                                );
                            }))
                    }))
                    .child(if has_key && self.state.preferences.active.is_none() {
                        design::primary_button(
                            "settings-key-choose-model",
                            "Next: pick a chat model →",
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.open_model_home(cx);
                        }))
                    } else {
                        design::button(
                            "settings-key-choose-model",
                            "Pick a chat model",
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.open_model_home(cx);
                        }))
                    })
                    .child(back_button(cx)),
            )
            .child(steps)
            .child(caption(
                "“Check key” verifies the connection. It doesn't send a chat message or cost anything.",
                cx,
            ))
    }

    pub(crate) fn save_agent_settings(&mut self, settings: AgentSettings, cx: &mut Context<Self>) {
        self.state.preferences.agent_settings = settings.clone();
        self.send(ModelCommand::SetAgentSettings { settings }, cx);
    }

    pub fn open_openrouter_key_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connections_page = true;
        self.settings_open = false;
        self.home_open = false;
        self.open_kind = Some(sovra_core::CatalogueKind::OnlineAi);
        let connection = self
            .state
            .connections
            .iter()
            .find(|connection| connection.kind == ProviderKind::OpenRouter)
            .cloned()
            .unwrap_or_else(|| {
                sovra_core::models::ModelConnection::new("openrouter", ProviderKind::OpenRouter)
            });
        self.open_model_key(connection, None, window, cx);
    }

    pub fn open_ollama_setup(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.home_open = false;
        self.settings_open = false;
        self.connections_open = false;
        self.connection_form = None;
        self.manual_form = None;
        self.filter.scope = sovra_core::models::CatalogScope::Ollama;
        self.download_open = true;
        self.controls_dirty = true;
        self.ensure_ollama_library(cx);
        self.rebuild_rows();
        cx.notify();
    }

    pub fn open_openai_compatible_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connections_page = true;
        self.settings_open = false;
        self.home_open = false;
        self.open_kind = Some(sovra_core::CatalogueKind::CompatibleService);
        self.open_connection(None, window, cx);
        self.preset(
            "OpenAI compatible server",
            ProviderKind::OpenAiCompatible,
            ProviderKind::OpenAiCompatible.default_url(),
            Authentication::None,
            window,
            cx,
        );
    }

    pub fn open_model_catalog(&mut self, cx: &mut Context<Self>) {
        self.home_open = false;
        self.settings_open = false;
        self.connections_open = false;
        self.connection_form = None;
        self.manual_form = None;
        self.form_subscriptions.clear();
        self.controls_dirty = true;
        self.rebuild_rows();
        cx.notify();
    }
}
