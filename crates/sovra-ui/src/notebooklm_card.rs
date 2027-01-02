//! The `NotebookLM` card on the Connections tab.
//!
//! Supports both Google's Personal Gemini Notebook API (`notebook.googleapis.com/v1`,
//! Public Preview) and Enterprise `NotebookLM` (`discoveryengine.googleapis.com/v1alpha`)
//! using one isolated connection separate from consumer Google.
//!
//! First-time setup is two plain steps: choose Personal or Enterprise, then enter a
//! Google Cloud project ID (or project number) and press **Connect `NotebookLM`**.
//! Destructive or sharing actions always show an Allow card above the workspace.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, button::ButtonVariants as _,
    checkbox::Checkbox, h_flex, input::InputState, switch::Switch, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window, div,
};
use sovra_core::Command;
use sovra_core::notebooklm::{
    APPROVAL_NOTE, CLOUD_CONSOLE_URL, ClientSecret, DESKTOP_CLIENT_NEEDED, NotebookLmAccount,
    NotebookLmApproval, NotebookLmCommand, NotebookLmConnection, NotebookLmLocation,
    NotebookLmMode, NotebookLmSettings, NotebookLmState, WEB_APP_URL, validate_project_id,
};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::google_card::TryAsking;
use crate::model_connection_editor::field;
use crate::shell::Shell;

/// Plain-English examples shown under a connected `NotebookLM` account.
const PERSONAL_EXAMPLES: [&str; 2] = [
    "List my NotebookLM notebooks and what sources are inside them.",
    "Create a notebook called Holiday Planning and add my notes.",
];

const ENTERPRISE_EXAMPLES: [&str; 3] = [
    "Ask my project notebook what changed this week.",
    "Create an audio overview for my research notebook.",
    "Summarize the latest sources in my team notebook.",
];

/// Reads the `NotebookLM` state the shell folds; keeps only form & UI disclosure state.
pub(crate) struct NotebookLmCard {
    shell: WeakEntity<Shell>,
    /// Local copy of settings being edited before signing in or saving.
    draft: NotebookLmSettings,
    /// Last settings pushed from the runtime, used to avoid overwriting active edits.
    last_runtime_settings: NotebookLmSettings,
    /// Whether the project ID input has been seeded from runtime settings.
    project_seeded: bool,
    /// The Disconnect button asks once more before forgetting the sign-in.
    confirm_disconnect: bool,
    /// The bring-your-own Google desktop client form stays folded by default.
    show_client_form: bool,
    project_id: Entity<InputState>,
    client_id: Entity<InputState>,
    client_secret: Entity<InputState>,
}

impl EventEmitter<TryAsking> for NotebookLmCard {}

impl NotebookLmCard {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            shell,
            draft: NotebookLmSettings::default(),
            last_runtime_settings: NotebookLmSettings::default(),
            project_seeded: false,
            confirm_disconnect: false,
            show_client_form: false,
            project_id: cx.new(|cx| {
                InputState::new(window, cx).placeholder("e.g. my-notebook-project or 123456789012")
            }),
            client_id: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Ends with .apps.googleusercontent.com")
            }),
            client_secret: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Optional — only if your project has one")
                    .masked(true)
            }),
        }
    }

    fn sync_from_runtime(
        &mut self,
        runtime: &NotebookLmSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if *runtime != self.last_runtime_settings {
            let had_project_edit = self.project_seeded
                && self.project_id.read(cx).value().trim()
                    != self.last_runtime_settings.project_id.trim();
            self.draft.mode = runtime.mode;
            self.draft.location = runtime.location;
            self.draft.read_only = runtime.read_only;
            self.draft.include_drive = runtime.include_drive;
            self.draft.paused = runtime.paused;
            if !had_project_edit && !runtime.project_id.is_empty() {
                self.project_id.update(cx, |input, cx| {
                    input.set_value(runtime.project_id.clone(), window, cx);
                });
                self.draft.project_id.clone_from(&runtime.project_id);
                self.project_seeded = true;
            }
            self.last_runtime_settings = runtime.clone();
        } else if !self.project_seeded && !runtime.project_id.is_empty() {
            self.project_id.update(cx, |input, cx| {
                input.set_value(runtime.project_id.clone(), window, cx);
            });
            self.draft.project_id.clone_from(&runtime.project_id);
            self.project_seeded = true;
        }
    }

    fn current_settings(&self, cx: &App) -> NotebookLmSettings {
        let mut settings = self.draft.clone();
        self.project_id
            .read(cx)
            .value()
            .trim()
            .clone_into(&mut settings.project_id);
        if settings.mode == NotebookLmMode::Personal {
            settings.include_drive = false;
        }
        settings
    }

    fn save_settings_and_notify(&mut self, settings: NotebookLmSettings, cx: &mut Context<Self>) {
        self.draft = settings.clone();
        send(NotebookLmCommand::SaveSettings(settings), cx);
        cx.notify();
    }

    fn set_mode(&mut self, mode: NotebookLmMode, cx: &mut Context<Self>) {
        let mut settings = self.current_settings(cx);
        settings.mode = mode;
        if mode == NotebookLmMode::Personal {
            settings.include_drive = false;
        }
        self.save_settings_and_notify(settings, cx);
    }

    fn set_location(&mut self, location: NotebookLmLocation, cx: &mut Context<Self>) {
        let mut settings = self.current_settings(cx);
        settings.location = location;
        self.save_settings_and_notify(settings, cx);
    }

    fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        let mut settings = self.current_settings(cx);
        settings.read_only = read_only;
        self.save_settings_and_notify(settings, cx);
    }

    fn set_include_drive(&mut self, include_drive: bool, cx: &mut Context<Self>) {
        let mut settings = self.current_settings(cx);
        settings.include_drive = include_drive;
        self.save_settings_and_notify(settings, cx);
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let settings = self.current_settings(cx);
        if validate_project_id(&settings.project_id).is_err() {
            return;
        }
        self.draft = settings.clone();
        send(NotebookLmCommand::SaveSettings(settings), cx);
        send(NotebookLmCommand::Connect, cx);
        cx.notify();
    }

    fn save_client(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let client_id = self.client_id.read(cx).value().trim().to_owned();
        if client_id.is_empty() {
            return;
        }
        let secret_text = self.client_secret.read(cx).value().trim().to_owned();
        let client_secret = (!secret_text.is_empty()).then(|| ClientSecret::new(secret_text));
        // Clear immediately so the secret is never left on screen after saving.
        self.client_secret.update(cx, |input, cx| {
            input.set_value(String::new(), window, cx);
        });
        send(
            NotebookLmCommand::SaveClient {
                client_id,
                client_secret,
            },
            cx,
        );
        self.show_client_form = false;
        cx.notify();
    }
}

impl Render for NotebookLmCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notebooklm = self
            .shell
            .upgrade()
            .map(|shell| shell.read(cx).workspace().notebooklm.clone())
            .unwrap_or_default();
        self.sync_from_runtime(&notebooklm.settings, window, cx);
        if !matches!(notebooklm.state, NotebookLmState::Connected(_)) {
            self.confirm_disconnect = false;
        }
        render(self, &notebooklm, cx)
    }
}

fn send(command: NotebookLmCommand, cx: &mut Context<NotebookLmCard>) {
    let _ = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::NotebookLm(command));
}

fn caption(text: impl Into<gpui_kit::SharedString>, cx: &Context<NotebookLmCard>) -> gpui_kit::Div {
    div()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(text.into())
}

fn paragraph(
    text: impl Into<gpui_kit::SharedString>,
    cx: &Context<NotebookLmCard>,
) -> gpui_kit::Div {
    div()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .child(text.into())
}

fn is_workspace_unsupported(notice: &str) -> bool {
    let lower = notice.to_ascii_lowercase();
    lower.contains("workspace_account_not_supported")
        || lower.contains("personal google accounts only")
        || lower.contains("switch notebooklm to enterprise")
}

fn is_api_disabled(notice: &str) -> bool {
    let lower = notice.to_ascii_lowercase();
    lower.contains("isn't enabled on google cloud project") || lower.contains("service_disabled")
}

fn enable_api_url(notebooklm: &NotebookLmConnection) -> String {
    let (mode, project_id) = match notebooklm.state.account() {
        Some(account) => (account.mode, account.project_id.trim()),
        None => (
            notebooklm.settings.mode,
            notebooklm.settings.project_id.trim(),
        ),
    };
    let service = match mode {
        NotebookLmMode::Personal => "notebook.googleapis.com",
        NotebookLmMode::Enterprise => "discoveryengine.googleapis.com",
    };
    if project_id.is_empty() {
        format!("https://console.cloud.google.com/apis/library/{service}")
    } else {
        format!("https://console.cloud.google.com/apis/library/{service}?project={project_id}")
    }
}

fn is_account_not_found(notice: &str) -> bool {
    let lower = notice.to_ascii_lowercase();
    lower.contains("account not found for user")
        || lower.contains("hasn't been opened on this google account")
}

fn render(
    view: &NotebookLmCard,
    notebooklm: &NotebookLmConnection,
    cx: &mut Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let body = match &notebooklm.state {
        NotebookLmState::Loading => h_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .items_center()
            .child(design::status_icon(IconName::LoaderCircle, |icon| {
                icon.size(t.layout.icon_small)
                    .flex_shrink_0()
                    .text_color(t.text_secondary)
            }))
            .child(caption("Checking your NotebookLM connection…", cx))
            .into_any_element(),
        NotebookLmState::Unavailable { reason } => unavailable(view, reason, cx).into_any_element(),
        NotebookLmState::NotConnected => setup_form(view, cx).into_any_element(),
        NotebookLmState::Connecting { url } => connecting(url, cx).into_any_element(),
        NotebookLmState::Connected(account) => {
            connected(account, view.confirm_disconnect, cx).into_any_element()
        }
        NotebookLmState::NeedsSignIn(account) => {
            needs_sign_in(view, account, cx).into_any_element()
        }
    };

    v_flex()
        .id("notebooklm-card")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .child(header(notebooklm, cx))
        .children(notebooklm.notice.clone().map(|notice| {
            let show_enterprise_fix = is_workspace_unsupported(&notice);
            let show_web_app_fix = is_account_not_found(&notice);
            let show_enable_api = is_api_disabled(&notice);
            let enable_url = enable_api_url(notebooklm);
            let any_fix = show_enterprise_fix || show_web_app_fix || show_enable_api;
            v_flex()
                .id("notebooklm-notice")
                .test_support()
                .role(Role::Status)
                .aria_label(notice.clone())
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .px(t.space.medium)
                .py(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap(t.space.small)
                        .child(
                            Icon::new(if any_fix {
                                IconName::TriangleAlert
                            } else {
                                IconName::BookOpen
                            })
                            .size(t.layout.icon_small)
                            .flex_shrink_0()
                            .text_color(if any_fix {
                                t.accent.amber
                            } else {
                                t.board.kinds.ai.ink
                            }),
                        )
                        .child(paragraph(notice, cx).flex_1()),
                )
                .children(any_fix.then(|| {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .children(show_enable_api.then(|| {
                            design::primary_button(
                                "notebooklm-enable-api",
                                "Enable API in Google Cloud",
                                cx,
                            )
                            .small()
                            .cursor_pointer()
                            .icon(Icon::new(IconName::ExternalLink))
                            .on_click(move |_, _, cx| cx.open_url(&enable_url))
                        }))
                        .children(show_enterprise_fix.then(|| {
                            design::primary_button(
                                "notebooklm-switch-enterprise",
                                "Switch to Enterprise mode",
                                cx,
                            )
                            .small()
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.set_mode(NotebookLmMode::Enterprise, cx);
                            }))
                        }))
                        .children(show_web_app_fix.then(|| {
                            design::button(
                                "notebooklm-open-webapp-recovery",
                                "Open notebooklm.google.com",
                                cx,
                            )
                            .small()
                            .cursor_pointer()
                            .icon(Icon::new(IconName::ExternalLink))
                            .on_click(|_, _, cx| cx.open_url(WEB_APP_URL))
                        }))
                }))
        }))
        .child(body)
}

fn header(
    notebooklm: &NotebookLmConnection,
    cx: &Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let status = notebooklm.state.status_label();
    let (pill_bg, pill_fg, icon_name, icon_color) = match &notebooklm.state {
        NotebookLmState::Connected(account) if account.paused => (
            t.tiles.neutral.background,
            t.tiles.neutral.foreground,
            IconName::Pause,
            t.accent.amber,
        ),
        NotebookLmState::Connected(_) => {
            let (bg, fg) = design::library::make_tone(t.board.kinds.start, cx);
            (bg, fg, IconName::CircleCheck, fg)
        }
        NotebookLmState::NeedsSignIn(_) | NotebookLmState::Unavailable { .. } => (
            t.tiles.neutral.background,
            t.tiles.neutral.foreground,
            IconName::TriangleAlert,
            t.accent.amber,
        ),
        NotebookLmState::Loading | NotebookLmState::Connecting { .. } => (
            t.tiles.neutral.background,
            t.tiles.neutral.foreground,
            IconName::LoaderCircle,
            t.tiles.neutral.foreground,
        ),
        NotebookLmState::NotConnected => (
            t.tiles.neutral.background,
            t.tiles.neutral.foreground,
            IconName::Circle,
            t.tiles.neutral.foreground,
        ),
    };
    let read_only = notebooklm
        .state
        .account()
        .is_some_and(|account| account.read_only);
    // ConnectionsView already renders the Indigo NotebookLM icon + title + linked status.
    // Keep only the live status and read-only pills here (stable IDs preserved).
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.compact)
        .items_center()
        .child(
            h_flex()
                .id("notebooklm-status")
                .test_support()
                .role(Role::Status)
                .aria_label(status)
                .max_w_full()
                .gap(t.space.compact)
                .items_center()
                .px(t.space.small)
                .py(t.space.hair)
                .rounded(t.radius.pill)
                .bg(pill_bg)
                .text_color(pill_fg)
                .sovra_text(TextRole::Caption, cx)
                .child(design::status_icon(icon_name, |icon| {
                    icon.size(t.layout.icon_small)
                        .flex_shrink_0()
                        .text_color(icon_color)
                }))
                .child(div().min_w_0().whitespace_normal().child(status)),
        )
        .children(read_only.then(|| {
            h_flex()
                .id("notebooklm-readonly-badge")
                .test_support()
                .aria_label("Read-only mode is on")
                .gap(t.space.hair)
                .items_center()
                .px(t.space.small)
                .py(t.space.hair)
                .rounded(t.radius.pill)
                .bg(t.tiles.neutral.background)
                .text_color(t.tiles.neutral.foreground)
                .sovra_text(TextRole::Caption, cx)
                .child(
                    Icon::new(IconName::ShieldCheck)
                        .size(t.layout.icon_small)
                        .flex_shrink_0(),
                )
                .child("Read-only")
        }))
}

fn step_heading(
    number: &'static str,
    title: &'static str,
    cx: &Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (bg, fg) = design::library::make_tone(t.board.kinds.ai, cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .child(
            h_flex()
                .flex_shrink_0()
                .size(t.board.tile_small)
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(bg)
                .text_color(fg)
                .sovra_text(TextRole::Caption, cx)
                .child(number),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(title),
        )
}

fn mode_card(
    mode: NotebookLmMode,
    selected: bool,
    cx: &mut Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (tint_bg, tint_fg) = design::library::make_tone(t.board.kinds.ai, cx);
    let id = match mode {
        NotebookLmMode::Personal => "notebooklm-mode-personal",
        NotebookLmMode::Enterprise => "notebooklm-mode-enterprise",
    };
    let surface = if selected {
        v_flex()
            .sovra_surface(Surface::Matte, cx)
            .border_color(tint_fg)
    } else {
        v_flex().sovra_surface(Surface::Subtle, cx)
    };
    design::library::plain_button(id, cx)
        .cursor_pointer()
        .accessibility_label(format!(
            "{}{}: {}",
            mode.label(),
            if selected { " (selected)" } else { "" },
            mode.explanation()
        ))
        .w_full()
        .min_w_0()
        .h_auto()
        .p_0()
        .child(
            surface
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .p(t.space.small)
                .rounded(t.radius.card)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(t.space.compact)
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .text_left()
                                .sovra_text(TextRole::Item, cx)
                                .child(mode.label()),
                        )
                        .children(selected.then(|| {
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(t.space.hair)
                                .px(t.space.small)
                                .py(t.space.hair)
                                .rounded(t.radius.pill)
                                .bg(tint_bg)
                                .text_color(tint_fg)
                                .sovra_text(TextRole::Caption, cx)
                                .child(Icon::new(IconName::CircleCheck).size(t.layout.icon_small))
                                .child("Selected")
                        })),
                )
                .child(caption(mode.explanation(), cx).text_left().line_clamp(2)),
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            view.set_mode(mode, cx);
        }))
}

fn location_selector(
    selected: NotebookLmLocation,
    cx: &mut Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("notebooklm-location-group")
        .test_support()
        .role(Role::Group)
        .aria_label("Enterprise data location")
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(caption("Data residency location", cx))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .children(NotebookLmLocation::ALL.into_iter().map(|loc| {
                    let is_selected = loc == selected;
                    let id = match loc {
                        NotebookLmLocation::Global => "notebooklm-location-global",
                        NotebookLmLocation::Us => "notebooklm-location-us",
                        NotebookLmLocation::Eu => "notebooklm-location-eu",
                    };
                    let btn = if is_selected {
                        design::primary_button(id, loc.label(), cx)
                    } else {
                        design::button(id, loc.label(), cx)
                    };
                    btn.small()
                        .cursor_pointer()
                        .accessibility_label(format!(
                            "Location: {}{}",
                            loc.label(),
                            if is_selected { " (selected)" } else { "" }
                        ))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.set_location(loc, cx);
                        }))
                })),
        )
        .child(caption(
            "Matches where your Google Cloud NotebookLM Enterprise data lives (uses official .rep. multi-region endpoints).",
            cx,
        ))
}

fn client_disclosure(
    view: &NotebookLmCard,
    cx: &mut Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    if !view.show_client_form {
        return div().w_full().min_w_0().child(
            design::button(
                "notebooklm-own-client",
                "Use your own Google desktop client",
                cx,
            )
            .ghost()
            .small()
            .cursor_pointer()
            .icon(Icon::new(IconName::ChevronRight))
            .on_click(cx.listener(|view, _, _, cx| {
                view.show_client_form = true;
                cx.notify();
            })),
        );
    }
    let id_empty = view.client_id.read(cx).value().trim().is_empty();
    div().w_full().min_w_0().child(
        v_flex()
            .id("notebooklm-client-form")
            .test_support()
            .w_full()
            .min_w_0()
            .p(t.space.medium)
            .gap(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(paragraph(DESKTOP_CLIENT_NEEDED, cx))
            .child(field(
                "notebooklm-client-id",
                "Desktop client id",
                &view.client_id,
                "Copy it from your Google Cloud project. It ends with .apps.googleusercontent.com.",
                cx,
            ))
            .child(field(
                "notebooklm-client-secret",
                "Client secret (optional)",
                &view.client_secret,
                "Stored safely on this computer and never shown again after saving.",
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("notebooklm-save-client", "Save client", cx)
                            .cursor_pointer()
                            .disabled(id_empty)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.save_client(window, cx)),
                            ),
                    )
                    .child(
                        design::button("notebooklm-client-hide", "Hide", cx)
                            .ghost()
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.show_client_form = false;
                                cx.notify();
                            })),
                    ),
            ),
    )
}

fn unavailable(
    view: &NotebookLmCard,
    reason: &str,
    cx: &mut Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("notebooklm-unavailable")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .p(t.space.medium)
                .gap(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap(t.space.small)
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .flex_shrink_0()
                                .text_color(t.accent.amber),
                        )
                        .child(paragraph(DESKTOP_CLIENT_NEEDED, cx).flex_1()),
                )
                .children((!reason.trim().is_empty()).then(|| caption(reason.to_owned(), cx))),
        )
        .child(client_disclosure(view, cx))
}

fn setup_form(view: &NotebookLmCard, cx: &mut Context<NotebookLmCard>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mode = view.draft.mode;
    let project_text = view.project_id.read(cx).value().trim().to_owned();
    let project_valid = validate_project_id(&project_text).is_ok();
    let project_hint = match mode {
        NotebookLmMode::Personal => {
            "Your Google Cloud project ID with the Gemini Notebook API enabled (e.g. my-notebook-project)."
        }
        NotebookLmMode::Enterprise => {
            "Your Google Cloud project number or ID with Discovery Engine enabled (e.g. 123456789012)."
        }
    };
    let project_label = match mode {
        NotebookLmMode::Personal => "Google Cloud Project ID",
        NotebookLmMode::Enterprise => "Google Cloud Project Number (or ID)",
    };

    let mut form = v_flex()
        .id("notebooklm-setup-form")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(step_heading("1", "Choose your NotebookLM mode", cx))
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(mode_card(
                            NotebookLmMode::Personal,
                            mode == NotebookLmMode::Personal,
                            cx,
                        ))
                        .child(mode_card(
                            NotebookLmMode::Enterprise,
                            mode == NotebookLmMode::Enterprise,
                            cx,
                        )),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.medium)
                .child(step_heading("2", "Enter your Google Cloud project", cx))
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(t.space.medium)
                        .gap(t.space.medium)
                        .sovra_surface(Surface::Matte, cx)
                        .child(field(
                            "notebooklm-project-id",
                            project_label,
                            &view.project_id,
                            project_hint,
                            cx,
                        ))
                        .children((mode == NotebookLmMode::Enterprise).then(|| {
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(t.space.medium)
                                .child(location_selector(view.draft.location, cx))
                                .child(
                                    Checkbox::new("notebooklm-include-drive")
                                        .cursor_pointer()
                                        .label("Allow Google Drive sources (adds read-only Drive access)")
                                        .checked(view.draft.include_drive)
                                        .on_click(cx.listener(|view, checked: &bool, _, cx| {
                                            view.set_include_drive(*checked, cx);
                                        })),
                                )
                        }))
                        .child(
                            h_flex().w_full().min_w_0().flex_wrap().child(
                                Switch::new("notebooklm-read-only")
                                    .cursor_pointer()
                                    .checked(view.draft.read_only)
                                    .label("Read-only mode (recommended to start safely)")
                                    .accessibility_label(
                                        "Turn on read-only mode to block changes and uploads",
                                    )
                                    .on_click(cx.listener(|view, checked: &bool, _, cx| {
                                        view.set_read_only(*checked, cx);
                                    })),
                            ),
                        ),
                ),
        );

    if !project_text.is_empty()
        && let Err(err) = validate_project_id(&project_text)
    {
        form = form.child(
            div()
                .id("notebooklm-project-error")
                .test_support()
                .role(Role::Alert)
                .aria_label(err.to_string())
                .sovra_text(TextRole::Caption, cx)
                .text_color(cx.theme().danger)
                .child(err.to_string()),
        );
    }

    form.child(
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .items_center()
            .child(
                design::primary_button("notebooklm-connect", "Connect NotebookLM", cx)
                    .cursor_pointer()
                    .disabled(!project_valid)
                    .icon(Icon::new(IconName::Plug))
                    .on_click(cx.listener(|view, _, _, cx| view.connect(cx))),
            )
            .child(
                design::button("notebooklm-cloud-console", "Open Google Cloud Console", cx)
                    .ghost()
                    .small()
                    .cursor_pointer()
                    .icon(Icon::new(IconName::ExternalLink))
                    .on_click(|_, _, cx| cx.open_url(CLOUD_CONSOLE_URL)),
            ),
    )
    .child(client_disclosure(view, cx))
    .child(caption(
        "You'll sign in on Google's own page in your browser. Sovra keeps NotebookLM credentials \
         separate from consumer Google, never sees your password, and asks Allow before deleting \
         or sharing anything.",
        cx,
    ))
}

fn connecting(url: &str, cx: &mut Context<NotebookLmCard>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let copy_url = url.to_owned();
    v_flex()
        .id("notebooklm-connecting")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .p(t.space.medium)
        .sovra_surface(Surface::Matte, cx)
        .child(paragraph(
            "Your web browser has opened Google's sign-in page for NotebookLM.",
            cx,
        ))
        .child(caption(
            "Choose your account, allow access, and return here once the page confirms you're connected.",
            cx,
        ))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::primary_button("notebooklm-open-signin", "Open sign-in page", cx)
                        .cursor_pointer()
                        .icon(Icon::new(IconName::ExternalLink))
                        .on_click(cx.listener(|_, _, _, cx| {
                            send(NotebookLmCommand::OpenSignInPage, cx);
                        })),
                )
                .child(
                    design::button("notebooklm-copy-link", "Copy link", cx)
                        .cursor_pointer()
                        .icon(Icon::new(IconName::Copy))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                        }),
                )
                .child(
                    design::button("notebooklm-cancel", "Cancel", cx)
                        .ghost()
                        .cursor_pointer()
                        .on_click(cx.listener(|_, _, _, cx| send(NotebookLmCommand::Cancel, cx))),
                ),
        )
}

fn identity(account: &NotebookLmAccount, cx: &Context<NotebookLmCard>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (avatar_bg, avatar_fg) = design::library::make_tone(t.board.kinds.ai, cx);
    let name = if account.name.trim().is_empty() {
        account.email.clone()
    } else {
        account.name.clone()
    };
    let pill = |id: &'static str, text: &'static str, bg, fg| {
        div()
            .id(id)
            .test_support()
            .aria_label(text)
            .px(t.space.small)
            .py(t.space.hair)
            .rounded(t.radius.pill)
            .bg(bg)
            .text_color(fg)
            .sovra_text(TextRole::Caption, cx)
            .child(text)
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            h_flex()
                .id("notebooklm-account")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .items_center()
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .size(t.layout.profile_avatar)
                        .rounded_full()
                        .bg(avatar_bg)
                        .text_color(avatar_fg)
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(account.initial()),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .text_ellipsis()
                                .child(name),
                        )
                        .child(caption(account.email.clone(), cx).text_ellipsis()),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .child(pill(
                    "notebooklm-mode-pill",
                    account.mode.label(),
                    avatar_bg,
                    avatar_fg,
                ))
                .children((account.mode == NotebookLmMode::Enterprise).then(|| {
                    pill(
                        "notebooklm-location-pill",
                        account.location.label(),
                        t.tiles.neutral.background,
                        t.tiles.neutral.foreground,
                    )
                }))
                .children((!account.project_id.is_empty()).then(|| {
                    div()
                        .id("notebooklm-project-pill")
                        .test_support()
                        .aria_label(format!("Google Cloud project {}", account.project_id))
                        .px(t.space.small)
                        .py(t.space.hair)
                        .rounded(t.radius.pill)
                        .bg(t.tiles.neutral.background)
                        .text_color(t.tiles.neutral.foreground)
                        .sovra_text(TextRole::Caption, cx)
                        .child(format!("Project: {}", account.project_id))
                })),
        )
}

fn capabilities_for(account: &NotebookLmAccount) -> Vec<&'static str> {
    match account.mode {
        NotebookLmMode::Personal => {
            if account.read_only {
                vec![
                    "List and inspect notebooks (read-only mode)",
                    "Inspect source details and processing status",
                    "Changes and file uploads are blocked while read-only is on",
                ]
            } else {
                vec![
                    "List, create, inspect and rename notebooks",
                    "Add web, text and file sources (up to 200 MiB)",
                    "Inspect source processing status",
                ]
            }
        }
        NotebookLmMode::Enterprise => {
            if account.read_only {
                vec![
                    "List and inspect notebooks and sources (read-only mode)",
                    "Ask questions across notebook sources",
                    "Deletes, sharing, uploads and audio edits are blocked while read-only is on",
                ]
            } else {
                vec![
                    "List, create, inspect and delete notebooks (with Allow)",
                    "Add web, text, file, YouTube and Drive sources",
                    "Share notebooks and manage roles (with Allow)",
                    "Generate and delete Audio Overviews (with Allow)",
                    "Ask questions across notebook sources",
                ]
            }
        }
    }
}

fn connected(
    account: &NotebookLmAccount,
    confirm_disconnect: bool,
    cx: &mut Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let paused = account.paused;
    let capabilities = capabilities_for(account);
    let examples_source: &[&'static str] = match account.mode {
        NotebookLmMode::Personal => &PERSONAL_EXAMPLES,
        NotebookLmMode::Enterprise => &ENTERPRISE_EXAMPLES,
    };
    let examples: Vec<_> = examples_source
        .iter()
        .enumerate()
        .map(|(index, prompt)| {
            let label = format!("“{prompt}”");
            design::button(("notebooklm-try", index), "", cx)
                .small()
                .ghost()
                .cursor_pointer()
                .h_auto()
                .min_h(t.layout.compact_control_height)
                .px(t.space.small)
                .py(t.space.compact)
                .accessibility_label(label.clone())
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .whitespace_normal()
                        .text_left()
                        .child(label),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(TryAsking {
                        prompt: (*prompt).to_owned(),
                    });
                }))
                .into_any_element()
        })
        .collect();

    let disconnect = if confirm_disconnect {
        v_flex()
            .id("notebooklm-disconnect-confirm")
            .test_support()
            .w_full()
            .min_w_0()
            .p(t.space.medium)
            .gap(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .items_start()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .flex_shrink_0()
                            .text_color(t.accent.amber),
                    )
                    .child(
                        paragraph(
                            "Disconnect NotebookLM? Sovra will stop accessing your notebooks until you sign in again.",
                            cx,
                        )
                        .flex_1(),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("notebooklm-disconnect-yes", "Disconnect", cx)
                            .danger()
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.confirm_disconnect = false;
                                send(NotebookLmCommand::Disconnect, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("notebooklm-disconnect-no", "Keep connected", cx)
                            .ghost()
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.confirm_disconnect = false;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    } else {
        design::button("notebooklm-disconnect", "Disconnect NotebookLM", cx)
            .ghost()
            .cursor_pointer()
            .on_click(cx.listener(|view, _, _, cx| {
                view.confirm_disconnect = true;
                cx.notify();
            }))
            .into_any_element()
    };

    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .p(t.space.medium)
                .gap(t.space.medium)
                .sovra_surface(Surface::Matte, cx)
                .child(identity(account, cx))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::button(
                                "notebooklm-pause-toggle",
                                if paused {
                                    "Resume NotebookLM"
                                } else {
                                    "Pause NotebookLM"
                                },
                                cx,
                            )
                            .cursor_pointer()
                            .icon(Icon::new(if paused {
                                IconName::Play
                            } else {
                                IconName::Pause
                            }))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                send(NotebookLmCommand::SetPaused(!paused), cx);
                            })),
                        )
                        .child(
                            design::button(
                                "notebooklm-test-connection",
                                "Check connection",
                                cx,
                            )
                            .cursor_pointer()
                            .icon(Icon::new(IconName::RefreshCw))
                            .on_click(cx.listener(|_, _, _, cx| {
                                send(NotebookLmCommand::TestConnection, cx);
                            })),
                        )
                        .children(account.via_google.then(|| {
                            div()
                                .id("notebooklm-via-google")
                                .test_support()
                                .aria_label("Connected via your Google account")
                                .px(t.space.small)
                                .py(t.space.hair)
                                .rounded(t.radius.pill)
                                .bg(t.tiles.neutral.background)
                                .text_color(t.tiles.neutral.foreground)
                                .sovra_text(TextRole::Caption, cx)
                                .child("Connected via Google")
                        }))
                        .child(
                            design::button(
                                "notebooklm-open-webapp",
                                "Open notebooklm.google.com",
                                cx,
                            )
                            .ghost()
                            .small()
                            .cursor_pointer()
                            .icon(Icon::new(IconName::ExternalLink))
                            .on_click(|_, _, cx| cx.open_url(WEB_APP_URL)),
                        )
                        .child(
                            design::button(
                                "notebooklm-open-cloud-console",
                                "Open Google Cloud Console",
                                cx,
                            )
                            .ghost()
                            .small()
                            .cursor_pointer()
                            .icon(Icon::new(IconName::ExternalLink))
                            .on_click(|_, _, cx| cx.open_url(CLOUD_CONSOLE_URL)),
                        ),
                ),
        )
        .child(
            v_flex()
                .id("notebooklm-capabilities")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(format!("What {} can do", account.mode.label())),
                )
                .children(capabilities.into_iter().map(|line| {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap(t.space.small)
                        .child(
                            Icon::new(IconName::CircleCheck)
                                .size(t.layout.icon_small)
                                .flex_shrink_0()
                                .text_color(t.board.kinds.ai.ink),
                        )
                        .child(caption(line, cx).flex_1())
                }))
                .children((account.mode == NotebookLmMode::Personal).then(|| {
                    caption(
                        "Delete, share, Drive/YouTube imports, Audio Overviews and Q&A require Enterprise mode.",
                        cx,
                    )
                })),
        )
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(caption("Try asking Sovra:", cx))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .children(examples),
                ),
        )
        .child(h_flex().w_full().min_w_0().flex_wrap().child(disconnect))
}

fn needs_sign_in(
    view: &NotebookLmCard,
    account: &NotebookLmAccount,
    cx: &mut Context<NotebookLmCard>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(identity(account, cx))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .items_start()
                .px(t.space.medium)
                .py(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .flex_shrink_0()
                        .text_color(t.accent.amber),
                )
                .child(
                    paragraph(
                        "Google needs you to sign in to NotebookLM again before Sovra can continue.",
                        cx,
                    )
                    .flex_1(),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::primary_button("notebooklm-reconnect", "Sign in again", cx)
                        .cursor_pointer()
                        .icon(Icon::new(IconName::Plug))
                        .on_click(cx.listener(|_, _, _, cx| send(NotebookLmCommand::Connect, cx))),
                )
                .child(
                    design::button("notebooklm-disconnect-expired", "Disconnect", cx)
                        .ghost()
                        .cursor_pointer()
                        .on_click(cx.listener(|_, _, _, cx| {
                            send(NotebookLmCommand::Disconnect, cx);
                        })),
                ),
        )
        .child(client_disclosure(view, cx))
}

/// The Allow cards for destructive or sharing `NotebookLM` actions, shown above every page
/// so the person sees them wherever they are. Nothing happens until they press Allow.
pub(crate) fn render_approvals(notebooklm: &NotebookLmConnection, cx: &App) -> Option<AnyElement> {
    let first = notebooklm.asking.first()?;
    let t = design::tokens(cx);
    let waiting = notebooklm.asking.len();
    Some(
        div()
            .id("notebooklm-approvals")
            .test_support()
            .w_full()
            .flex_shrink_1()
            .min_h_0()
            .max_h(gpui_kit::relative(t.layout.approval_card_share))
            .overflow_y_scroll()
            .px(t.space.medium)
            .pt(t.space.small)
            .child(
                v_flex()
                    .w_full()
                    .max_w(t.layout.reading_width)
                    .mx_auto()
                    .child(approval_card(first, waiting, cx)),
            )
            .into_any_element(),
    )
}

fn approval_card(card: &NotebookLmApproval, waiting: usize, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let id = card.id;
    let heading = format!("Sovra would like to: {}", card.action);
    let line = |text: String| {
        div()
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Body, cx)
            .text_color(t.text_secondary)
            .child(text)
    };
    let url = card.url.clone();
    let buttons = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.small)
        .child(
            design::primary_button("notebooklm-approval-allow", "Allow", cx)
                .cursor_pointer()
                .on_click(move |_, _, cx| answer(id, true, cx)),
        )
        .child(
            design::button("notebooklm-approval-deny", "Don't allow", cx)
                .cursor_pointer()
                .on_click(move |_, _, cx| answer(id, false, cx)),
        )
        .child(
            design::button("notebooklm-approval-look", "Open NotebookLM first", cx)
                .ghost()
                .cursor_pointer()
                .icon(Icon::new(IconName::ExternalLink))
                .on_click(move |_, _, cx| cx.open_url(&url)),
        );
    v_flex()
        .id("notebooklm-approval")
        .test_support()
        .role(Role::Alert)
        .aria_label(heading.clone())
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Matte, cx)
        .border_color(cx.theme().warning)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .flex_shrink_0()
                        .text_color(t.accent.amber),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id("notebooklm-approval-action")
                                .test_support()
                                .aria_label(heading.clone())
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(heading),
                        )
                        .child(
                            div()
                                .id("notebooklm-approval-target")
                                .test_support()
                                .aria_label(format!("In NotebookLM: {}", card.target))
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(format!("In NotebookLM: {}", card.target)),
                        ),
                ),
        )
        .child(
            v_flex()
                .id("notebooklm-approval-details")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .children(card.details.iter().map(|detail| line(detail.clone())))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(APPROVAL_NOTE),
                ),
        )
        .child(buttons)
        .children((waiting > 1).then(|| {
            div()
                .id("notebooklm-approval-more")
                .test_support()
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(format!("{} more waiting after this one.", waiting - 1))
        }))
}

fn answer(id: u64, allow: bool, cx: &mut App) {
    let _ = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::NotebookLm(NotebookLmCommand::Answer { id, allow }));
}
