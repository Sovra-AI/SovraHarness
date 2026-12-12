//! The Plugins page: the plugins you have as cards, ways to add one, and a catalog's
//! listing. Everything it changes goes through `PluginCommand`; it never runs a package.
//! A plugin that brings code is turned on only after its card has shown what the
//! code can reach and the person has chosen **Allow and turn on**.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, Icon, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window, div, relative,
};
use sovra_core::{
    Command,
    mcp::{McpCommand, McpPhase},
    plugins::{
        CODE_API_VERSION, InstalledPlugin, LocalStep, OFFICIAL_PLUGINS, OfficialPlugin,
        PLUGIN_TEMPLATE, PluginChanges, PluginCommand, PluginEntry, PluginEvent, PluginPackage,
        PluginState, WORKSPACE_API_VERSION, WorkspaceCommand, WorkspaceEvent, WorkspaceExample,
        local_readiness, official_plugin,
    },
};

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole},
    shell::Shell,
    skill_library::tile,
};

const INSTALLED_PAGE_SIZE: usize = 20;
/// Room for each official plugin's action buttons in one ID range.
const OFFICIAL_ACTION_SLOTS: usize = 8;
mod board_setup;
mod cleanup;

#[derive(Clone)]
enum WorkspaceExit {
    Back,
    Reopen,
    Switch(String),
}

pub(crate) struct PluginBrowser {
    pub(crate) workspace: Option<(String, Entity<crate::plugin_workspace::WorkspaceView>)>,
    workspace_opening: Option<(String, u64)>,
    next_workspace_open: u64,
    workspace_exit: Option<WorkspaceExit>,
    open_after_approval: Option<String>,
    scroll: gpui_kit::ScrollHandle,
    pub(crate) state: PluginState,
    url: Entity<InputState>,
    github: Entity<InputState>,
    search: Entity<InputState>,
    installed_page: usize,
    /// The plugin whose **Remove** was pressed once; a second press removes it.
    confirm_remove: Option<String>,
    /// The code plugin whose **Turn on** was pressed; it turns on only after the
    /// person has seen what its code can reach and allowed it.
    confirm_code: Option<String>,
    /// The official plugin whose **Install** is running, so only its button says so.
    installing: Option<String>,
    /// The page column's width, so the two ways of adding sit side by side only
    /// when both fit.
    width_class: design::WidthClass,
    /// The board whose setup panel is open (a `code::DEVICE_MODELS` id).
    board: Option<&'static str>,
    board_address: Entity<InputState>,
    /// Used once to add this computer's SSH key, then cleared; never stored.
    board_password: Entity<InputState>,
    board_notice: Option<String>,
    /// The address whose key was last sent with a password, so a failure there
    /// offers the password again while a board that never answered doesn't.
    key_tried: Option<String>,
    /// "Which model is it?" for a Raspberry Pi or Pico, and what was chosen there.
    board_model: Entity<crate::widgets::select::Selector>,
    board_exact: Option<String>,
    _search: Subscription,
    _board_model: Subscription,
}

impl PluginBrowser {
    pub(crate) fn workspace_confirmation_open(&self) -> bool {
        self.workspace_exit.is_some()
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find a plugin by name or words"));
        let subscription = cx.subscribe(&search, |shell, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                shell.plugins.installed_page = 0;
                cx.notify();
            }
        });
        let board_model = crate::widgets::select::selector(Vec::new(), window, cx);
        let board_model_subscription = cx.subscribe(
            &board_model,
            |shell,
             _,
             event: &gpui_kit::component::select::SelectEvent<
                gpui_kit::component::searchable_list::SearchableVec<crate::widgets::select::Choice>,
            >,
             cx| {
                let gpui_kit::component::select::SelectEvent::Confirm(value) = event;
                shell.plugins.board_exact =
                    value.clone().filter(|value| value != board_setup::NOT_SURE);
                cx.notify();
            },
        );
        Self {
            workspace: None,
            workspace_opening: None,
            next_workspace_open: 0,
            workspace_exit: None,
            open_after_approval: None,
            scroll: gpui_kit::ScrollHandle::new(),
            state: PluginState::default(),
            url: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("https://publisher.github.io/plugins/catalog.json")
            }),
            github: cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://github.com/owner/repository")
            }),
            search,
            installed_page: 0,
            confirm_remove: None,
            confirm_code: None,
            installing: None,
            width_class: design::WidthClass::Compact,
            board: None,
            board_address: cx
                .new(|cx| InputState::new(window, cx).placeholder("pi@raspberrypi.local")),
            board_password: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("The board's password")
                    .masked(true)
            }),
            board_notice: None,
            key_tried: None,
            board_model,
            board_exact: None,
            _search: subscription,
            _board_model: board_model_subscription,
        }
    }
}

impl Shell {
    pub(crate) fn development_workspace(
        &self,
    ) -> Option<Entity<crate::plugin_workspace::WorkspaceView>> {
        (self.state.active_tab == sovra_core::NavTab::Plugins
            && self.plugins.workspace_exit.is_none())
        .then(|| {
            self.plugins
                .workspace
                .as_ref()
                .map(|(_, view)| view.clone())
        })
        .flatten()
    }

    pub(crate) fn close_plugin_workspace(&mut self) {
        self.plugins.workspace = None;
        self.plugins.workspace_opening = None;
        self.plugins.workspace_exit = None;
        self.plugins.open_after_approval = None;
    }

    pub(crate) fn observe_workspace_install(
        &mut self,
        event: &PluginEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            PluginEvent::Added {
                id,
                package,
                enabled: false,
                ..
            } if package.workspace.is_some() => {
                self.plugins.open_after_approval = Some(id.clone());
                self.plugins.confirm_code = Some(id.clone());
                self.plugins.scroll.set_offset(gpui_kit::Point::default());
            }
            PluginEvent::Added { id, .. } | PluginEvent::Details { id, .. } => {
                if self.plugins.open_after_approval.as_ref() == Some(id) {
                    self.plugins.confirm_code = Some(id.clone());
                }
            }
            PluginEvent::Loaded(library) => {
                if self.plugins.open_after_approval.as_ref().is_some_and(|id| {
                    library
                        .installed
                        .iter()
                        .any(|plugin| &plugin.entry.id == id && plugin.enabled)
                }) && let Some(id) = self.plugins.open_after_approval.take()
                {
                    self.open_plugin_workspace(id, cx);
                }
            }
            PluginEvent::Error(_) => self.plugins.open_after_approval = None,
            PluginEvent::Workspace(_)
            | PluginEvent::Catalog { .. }
            | PluginEvent::UpdateReady { .. }
            | PluginEvent::UpToDate { .. }
            | PluginEvent::Removed { .. }
            | PluginEvent::Busy => {}
        }
    }

    pub(crate) fn open_plugin_workspace(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some((current, _)) = &self.plugins.workspace {
            if *current != id {
                self.plugins.workspace_exit = Some(WorkspaceExit::Switch(id));
            }
            self.select_tab(sovra_core::NavTab::Plugins, cx);
            cx.notify();
            return;
        }
        self.start_plugin_workspace(id, cx);
    }

    fn start_plugin_workspace(&mut self, id: String, cx: &mut Context<Self>) {
        self.plugins.workspace = None;
        self.plugins.workspace_exit = None;
        self.plugins.next_workspace_open = self.plugins.next_workspace_open.saturating_add(1);
        let request_id = self.plugins.next_workspace_open;
        self.plugins.workspace_opening = Some((id.clone(), request_id));
        self.select_tab(sovra_core::NavTab::Plugins, cx);
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Plugins(PluginCommand::Workspace(
                WorkspaceCommand::Open {
                    plugin_id: id,
                    request_id,
                },
            )))
            .is_err()
        {
            self.plugins.workspace_opening = None;
            self.plugins.state.notice =
                "The workspace could not open because Sovra is not ready. Try again shortly."
                    .into();
            self.plugins.state.problem = true;
        }
        cx.notify();
    }

    pub(crate) fn plugin_workspace_event(
        &mut self,
        event: &WorkspaceEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            WorkspaceEvent::Opened {
                request_id,
                session,
                plugin_id,
                workspace,
                ..
            } => {
                if self
                    .plugins
                    .workspace_opening
                    .as_ref()
                    .is_some_and(|(id, pending)| id == plugin_id && pending == request_id)
                {
                    self.plugins.workspace_opening = None;
                    let client = cx.global::<RuntimeClient>().0.clone();
                    let view = cx.new(|cx| {
                        crate::plugin_workspace::WorkspaceView::new(
                            *session,
                            workspace.clone(),
                            client,
                            cx,
                        )
                    });
                    self.plugins.workspace = Some((plugin_id.clone(), view));
                } else {
                    let _ = cx.global::<RuntimeClient>().0.send(Command::Plugins(
                        PluginCommand::Workspace(WorkspaceCommand::Close { session: *session }),
                    ));
                }
            }
            WorkspaceEvent::Error {
                plugin_id,
                request_id,
                message,
            } => {
                if self
                    .plugins
                    .workspace_opening
                    .as_ref()
                    .is_some_and(|(id, pending)| id == plugin_id && pending == request_id)
                {
                    self.plugins.workspace_opening = None;
                    self.plugins.state.notice.clone_from(message);
                    self.plugins.state.problem = true;
                }
            }
            WorkspaceEvent::Closed { .. } | WorkspaceEvent::Replied { .. } => {
                if let Some((_, view)) = &self.plugins.workspace {
                    view.update(cx, |view, cx| view.apply(event, cx));
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn plugin_command(&mut self, command: PluginCommand, cx: &mut Context<Self>) {
        if self.plugins.state.busy {
            return;
        }
        self.plugins.confirm_remove = None;
        self.plugins.confirm_code = None;
        if !matches!(
            command,
            PluginCommand::AllowCode { .. }
                | PluginCommand::Inspect { .. }
                | PluginCommand::InstallExample(_)
        ) {
            self.plugins.open_after_approval = None;
        }
        self.plugins.installing = match &command {
            PluginCommand::InstallOfficial { id } => Some(id.clone()),
            PluginCommand::Browse { .. }
            | PluginCommand::Install { .. }
            | PluginCommand::NextPage
            | PluginCommand::PreviousPage
            | PluginCommand::Inspect { .. }
            | PluginCommand::SetEnabled { .. }
            | PluginCommand::AddFromGitHub { .. }
            | PluginCommand::CheckForUpdate { .. }
            | PluginCommand::ApplyUpdate { .. }
            | PluginCommand::Remove { .. }
            | PluginCommand::InstallExample(_)
            | PluginCommand::Workspace(_)
            | PluginCommand::AllowCode { .. } => None,
        };
        if matches!(&command, PluginCommand::Browse { .. }) {
            self.plugins.state.catalog = None;
        }
        let event = match cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Plugins(command))
        {
            Ok(()) => PluginEvent::Busy,
            Err(_) => PluginEvent::Error(
                "The runtime is unavailable. Try again when Sovra is ready.".into(),
            ),
        };
        self.plugins.state.apply(&event);
        cx.notify();
    }
}

/// The Plugins page. Plugins bring skills *and* suggested connections, so they have
/// their own page instead of living inside Skills or Connections.
pub(crate) fn page(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    if let Some((id, view)) = &shell.plugins.workspace {
        let id = id.clone();
        if let Some(exit) = shell.plugins.workspace_exit.clone() {
            // Give the confirmation the pane while retaining the browser entity
            // and its draft. Its actions must fit even at 200% in a short window.
            return v_flex()
                .size_full()
                .min_w_0()
                .min_h_0()
                .p(t.space.small)
                .gap(t.space.small)
                .child(
                    div()
                        .id("plugin-workspace-exit-message")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .sovra_text(TextRole::Body, cx)
                        .child("Save unfinished changes in the workspace before continuing."),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .flex_shrink_0()
                        .gap(t.space.small)
                        .child(
                            design::button("plugin-workspace-keep", "Keep working", cx).on_click(
                                cx.listener(|shell, _, _, cx| {
                                    shell.plugins.workspace_exit = None;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            design::button(
                                "plugin-workspace-confirm-exit",
                                match &exit {
                                    WorkspaceExit::Switch(_) => "Open other workspace",
                                    WorkspaceExit::Back => "Close workspace",
                                    WorkspaceExit::Reopen => "Reopen workspace",
                                },
                                cx,
                            )
                            .on_click(cx.listener(
                                move |shell, _, _, cx| {
                                    match &exit {
                                        WorkspaceExit::Switch(next) => {
                                            shell.start_plugin_workspace(next.clone(), cx);
                                        }
                                        WorkspaceExit::Back => shell.close_plugin_workspace(),
                                        WorkspaceExit::Reopen => {
                                            shell.start_plugin_workspace(id.clone(), cx);
                                        }
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .into_any_element();
        }
        return v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .p(t.space.small)
                    .gap(t.space.small)
                    .child(
                        design::button("plugin-workspace-back", "Back to Plugins", cx).on_click(
                            cx.listener(|shell, _, _, cx| {
                                shell.plugins.workspace_exit = Some(WorkspaceExit::Back);
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(shell.plugins.state.title(&id)),
                    )
                    .child(
                        design::button("plugin-workspace-reopen", "Reopen", cx).on_click(
                            cx.listener(move |shell, _, _, cx| {
                                shell.plugins.workspace_exit = Some(WorkspaceExit::Reopen);
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(view.clone())
            .into_any_element();
    }
    if shell.plugins.workspace_opening.is_some() {
        return v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .p(t.space.medium)
            .gap(t.space.small)
            .child(
                div()
                    .sovra_text(TextRole::Body, cx)
                    .child("Opening workspace…"),
            )
            .child(
                design::button("plugin-workspace-cancel", "Cancel", cx).on_click(cx.listener(
                    |shell, _, _, cx| {
                        shell.plugins.workspace_opening = None;
                        cx.notify();
                    },
                )),
            )
            .into_any_element();
    }
    v_flex()
        .id("sovra-plugins-view")
        .test_support()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(&shell.plugins.scroll)
        .items_center()
        .p(t.space.medium)
        .child(
            v_flex()
                .id("plugin-browser")
                .test_support()
                .relative()
                .w_full()
                .max_w(t.layout.page_width)
                .min_w_0()
                .mx_auto()
                .flex_shrink_0()
                .gap(t.space.large)
                // Measures this column, not the window, so the layout also fits
                // beside the sidebar and at large text sizes.
                .child(design::width_probe(cx, |shell: &mut Shell| {
                    &mut shell.plugins.width_class
                }))
                .child(design::page_header(
                    "Plugins",
                    "A plugin adds ready-made skills or tools to Sovra. Choose what to add and when to turn it on. Plugins you add yourself stay off until you turn them on.",
                    cx,
                ))
                .children(notice(&shell.plugins.state, cx))
                .children(shell.plugins.open_after_approval.as_ref().and_then(|id| {
                    shell.plugins.state.library.installed.iter().find(|plugin| &plugin.entry.id == id)
                }).map(|plugin| {
                    v_flex().id("plugin-workspace-next-step").test_support().w_full().min_w_0()
                        .child(plugin_card(0, plugin, shell, cx))
                }))
                .child(workspace_examples(shell, cx))
                .child(official_section(shell, cx))
                .child(installed_section(shell, cx))
                .child(add_section(shell, cx))
                .children(catalog_section(shell, cx)),
        )
        .into_any_element()
}

/// What just happened, or what went wrong. Hidden when there is nothing to say.
fn notice(state: &PluginState, cx: &Context<Shell>) -> Option<impl IntoElement + use<>> {
    let t = design::tokens(cx);
    if state.notice.is_empty() {
        return None;
    }
    let (icon, tone) = if state.problem {
        (IconName::TriangleAlert, t.tiles.categories[3])
    } else if state.busy {
        (IconName::LoaderCircle, t.tiles.neutral)
    } else {
        (IconName::Info, t.tiles.categories[1])
    };
    Some(
        h_flex()
            .id("plugin-notice")
            .test_support()
            .aria_label(state.notice.clone())
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .p(t.space.small)
            .rounded(t.radius.input)
            .border_l_2()
            .border_color(tone.foreground)
            .bg(tone.background)
            .child(design::status_icon(icon, |icon| {
                icon.flex_shrink_0()
                    .size(t.layout.icon_small)
                    .text_color(tone.foreground)
            }))
            .child(
                design::paragraph(state.notice.clone())
                    .id("plugin-notice-text")
                    .min_w_0()
                    .flex_1()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx),
            ),
    )
}

/// A section title with an optional count and a one-line explanation.
fn workspace_examples(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut section = v_flex().w_full().min_w_0().gap(t.space.small)
        .child(heading("Try an interactive workspace", None, "These samples are included with Sovra. They use no account, internet connection or AI model.", cx));
    let mut actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
    for (index, example) in WorkspaceExample::ALL.into_iter().enumerate() {
        let installed = shell
            .plugins
            .state
            .library
            .installed
            .iter()
            .find(|plugin| plugin.entry.id == example.id());
        let enabled = installed.is_some_and(|plugin| plugin.enabled);
        let exists = installed.is_some();
        actions = actions.child(
            design::button(("plugin-workspace-example", index), example.title(), cx)
                .disabled(shell.plugins.state.busy)
                .accessibility_label(format!("Try {}", example.title()))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if enabled {
                        shell.open_plugin_workspace(example.id().into(), cx);
                    } else {
                        shell.plugins.scroll.set_offset(gpui_kit::Point::default());
                        shell.plugins.open_after_approval = Some(example.id().into());
                        shell.plugin_command(
                            if exists {
                                PluginCommand::Inspect {
                                    id: example.id().into(),
                                }
                            } else {
                                PluginCommand::InstallExample(example)
                            },
                            cx,
                        );
                    }
                })),
        );
    }
    section = section.child(actions);
    section
}

fn heading(title: &str, count: Option<usize>, blurb: &str, cx: &Context<Shell>) -> Div {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(title.to_owned()),
                )
                .children(count.map(|count| pill(count.to_string(), t.tiles.neutral, cx))),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(blurb.to_owned()),
        )
}

fn pill(text: impl Into<SharedString>, tone: design::TileTone, cx: &Context<Shell>) -> Div {
    let t = design::tokens(cx);
    div()
        .flex_shrink_0()
        .px(t.space.small)
        .rounded(t.radius.pill)
        .bg(tone.background)
        .sovra_text(TextRole::Caption, cx)
        .text_color(tone.foreground)
        .child(text.into())
}

fn card(cx: &Context<Shell>) -> Div {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Glass, cx)
}

/// Where a plugin came from, in words. A GitHub plugin's "version" is a commit
/// ID, which means nothing to most people, so it stays out of the card; a
/// catalog's version is a real release number and is shown.
fn source(plugin: &InstalledPlugin) -> String {
    if WorkspaceExample::for_url(&plugin.catalog_url).is_some() {
        return "Included with Sovra · works offline".into();
    }
    match &plugin.github {
        None => format!("From a catalog · version {}", plugin.entry.version),
        Some(_) if official_plugin(&plugin.entry.id).is_some() => "Made by Sovra".to_owned(),
        Some(_) => "From GitHub".to_owned(),
    }
}

/// The name a plugin goes by: an official plugin's everyday name, else its own title.
fn display_title(plugin: &InstalledPlugin) -> String {
    official_plugin(&plugin.entry.id).map_or_else(
        || plugin.entry.title.clone(),
        |official| official.title.into(),
    )
}

/// How an official local service is shown once the person has added it.
/// Ready is the only state that may say Connected, and only together with a
/// live Connected phase.
enum HostFace {
    /// A saved connection, and no fresh probe yet.
    Checking { words: String },
    /// The probe is in. `action` is the one button, when Sovra cannot finish alone.
    Pending {
        words: String,
        action: Option<HostButton>,
    },
    /// Host is up, the service answered, and the connection is live.
    Ready,
}

enum HostButton {
    /// Opens the setup skill, which still asks before it installs anything.
    Install(String),
    /// Starts a program that is already installed. No second question.
    Start(String),
}

fn host_status(index: usize, words: String, cx: &Context<Shell>) -> impl IntoElement {
    let t = design::tokens(cx);
    div()
        .id(("plugin-official-host", index))
        .test_support()
        .w_full()
        .min_w_0()
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .aria_label(words.clone())
        .child(words)
}

fn host_action(
    index: usize,
    plugin: &'static OfficialPlugin,
    action: HostButton,
    busy: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (label, install) = match action {
        HostButton::Install(label) => (label, true),
        HostButton::Start(label) => (label, false),
    };
    let address = plugin
        .connection
        .map(|connection| connection.address.to_owned())
        .unwrap_or_default();
    let starter = plugin.starter();
    let command = plugin.command(starter);
    let prompt = starter.prompt.to_owned();
    let spoken = label.clone();
    design::primary_button(("plugin-official-host-action", index), label, cx)
        .accessibility_label(spoken)
        .disabled(busy)
        .on_click(cx.listener(move |shell, _, window, cx| {
            if install {
                // The setup skill asks before each install command.
                shell.stage_skill(&command, &prompt, window, cx);
            } else {
                let _ =
                    cx.global::<RuntimeClient>()
                        .0
                        .send(Command::Mcp(McpCommand::StartLocalHost {
                            address: address.clone(),
                        }));
            }
        }))
}

/// The picture on an official plugin's card.
fn official_icon(plugin: &OfficialPlugin) -> IconName {
    match plugin.repository {
        "Sovra-AI/sovra-compute-pool" => IconName::Cpu,
        "Sovra-AI/sovra-supabase" => IconName::Database,
        // A coding helper chosen in Code.
        _ if plugin.engine.is_some() => IconName::Code,
        _ => IconName::Puzzle,
    }
}

/// Plugins Sovra makes and keeps working, each installed and turned on with one click.
fn official_section(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut section = v_flex()
        .id("plugin-official")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(heading(
            "Made by Sovra",
            None,
            "Ready-made plugins from the Sovra team. One click installs everything and turns it on.",
            cx,
        ));
    section = section.child(crate::voice_view::panel(shell, true, cx));
    for (index, plugin) in OFFICIAL_PLUGINS.iter().enumerate() {
        section = section.child(official_card(index, plugin, shell, cx));
    }
    section
}

fn official_card(
    index: usize,
    plugin: &'static OfficialPlugin,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let browser = &shell.plugins;
    let state = &browser.state;
    let busy = state.busy;
    let id = plugin.id();
    let installed = state
        .library
        .installed
        .iter()
        .find(|installed| installed.entry.id == id);
    let enabled = installed.is_some_and(|installed| installed.enabled);
    let installing = busy && browser.installing.as_deref() == Some(id.as_str());
    let title = plugin.title;

    let status = match (installed.is_some(), enabled) {
        (true, true) => Some(pill("Installed · On", t.tiles.categories[2], cx)),
        (true, false) => Some(pill("Installed · Off", t.tiles.neutral, cx)),
        (false, _) => None,
    };
    let mut does = v_flex()
        .id(("plugin-official-about", index))
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("What it does"),
        );
    for line in plugin.does {
        does = does.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    Icon::new(IconName::Check)
                        .flex_shrink_0()
                        .size(t.layout.icon_small)
                        .text_color(t.tiles.categories[2].foreground),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(*line),
                ),
        );
    }

    let web = plugin.github().web_url();
    let learn = design::button(("plugin-official-learn", index), "Learn more", cx)
        .ghost()
        .icon(IconName::ExternalLink)
        .accessibility_label(format!("Learn more about {title} on its web page"))
        .on_click(move |_, _, cx| cx.open_url(&web));
    let row = || {
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
    };
    let caption = |text: &'static str, cx: &Context<Shell>| {
        div()
            .sovra_text(TextRole::Caption, cx)
            .text_color(t.text_secondary)
            .child(text)
    };
    let boards = !plugin.boards.is_empty();
    let mut actions = row();
    let mut choices = row();
    let mut setup = None;
    // A board plugin starts by choosing the board. That one click installs or turns
    // the plugin on when needed and opens the board's setup, so there is no separate
    // Install step to understand first.
    let open_board = plugin
        .boards
        .iter()
        .find(|board| browser.board == Some(**board));
    for (slot, board) in plugin.boards.iter().enumerate() {
        let Some(model) = sovra_core::code::device_model(board) else {
            continue;
        };
        let name = model.name.split(" (").next().unwrap_or(model.name);
        let open = browser.board == Some(model.id);
        if open && enabled {
            setup = Some(board_setup::panel(model, shell, cx));
        }
        let label = if open && installing {
            "Getting it ready…".to_owned()
        } else {
            name.to_owned()
        };
        let button = design::button(format!("plugin-official-code-{index}-{slot}"), label, cx);
        let button = if open || (open_board.is_none() && slot == 0) {
            button.primary()
        } else {
            button
        };
        let plugin_id = id.clone();
        choices = choices.child(
            design::with_status_icon(
                button,
                if open && installing {
                    IconName::LoaderCircle
                } else {
                    IconName::Cpu
                },
            )
            .accessibility_label(format!("{name}: connect it, then start developing for it"))
            .disabled(busy)
            .on_click(cx.listener(move |shell, _, window, cx| {
                if !enabled {
                    shell.plugin_command(
                        PluginCommand::InstallOfficial {
                            id: plugin_id.clone(),
                        },
                        cx,
                    );
                }
                shell.toggle_board_setup(model, window, cx);
            })),
        );
    }
    // A plugin that works through a service connects it first. When that service
    // names a host program, a saved Connected phase is not enough: the card follows
    // the fresh host and service check instead.
    let (saved_service, service_phase, host_report) = {
        let state = &shell.models().read(cx).services;
        let saved = plugin.connection.is_some_and(|connection| {
            state
                .services
                .iter()
                .any(|service| service.address == connection.address)
        });
        let phase = plugin.connection.and_then(|connection| {
            state
                .services
                .iter()
                .find(|service| service.address == connection.address)
                .map(|service| service.phase)
        });
        let report = plugin.connection.and_then(|connection| {
            state
                .local_services
                .iter()
                .find(|report| report.address == connection.address)
                .cloned()
        });
        (saved, phase, report)
    };
    let host_face = plugin
        .connection
        .filter(|_| enabled)
        .and_then(|connection| {
            let host = connection.host?;
            if !saved_service && host_report.is_none() {
                return None;
            }
            let Some(report) = host_report.as_ref() else {
                return Some(HostFace::Checking {
                    words: format!("Checking whether {} is running.", host.name),
                });
            };
            let decision = local_readiness(&host, report.host, report.service);
            if decision.ready && service_phase == Some(McpPhase::Connected) {
                return Some(HostFace::Ready);
            }
            let action = match decision.step {
                LocalStep::AskInstall { label } => Some(HostButton::Install(label)),
                LocalStep::AskStart { label } => Some(HostButton::Start(label)),
                LocalStep::StartHost | LocalStep::StartService | LocalStep::Ready => None,
            };
            Some(HostFace::Pending {
                words: decision.words,
                action,
            })
        });
    let connect = plugin.connection.filter(|_| enabled).map(|connection| {
        let phase = service_phase;
        let connected = phase == Some(McpPhase::Connected);
        let (label, icon) = match phase {
            Some(McpPhase::Connected) => ("Connected", IconName::Check),
            Some(McpPhase::Connecting) => ("Connecting…", IconName::LoaderCircle),
            Some(
                McpPhase::NeedsSignIn | McpPhase::NeedsClientDetails | McpPhase::NeedsApproval,
            ) => ("Finish signing in", IconName::Plug),
            Some(McpPhase::Saved | McpPhase::Failed) | None => ("Connect", IconName::Plug),
        };
        let label = format!("{label} {}", connection.name);
        let hint = if connected {
            "Connected. Sovra works through this connection."
        } else {
            "First, connect it. Press the button, then Add server on the page that opens. A service on this computer connects at once; an online one asks you to sign in in your browser."
        };
        let button = if connected {
            design::with_status_icon(
                design::button(("plugin-official-connect", index), label.clone(), cx)
                .ghost(),
                icon,
                )
                .disabled(true)
        } else {
            design::with_status_icon(
                design::primary_button(("plugin-official-connect", index), label.clone(), cx),
                icon,
                )
                .disabled(busy)
        };
        let name = connection.name.to_owned();
        let address = connection.address.to_owned();
        let button = button
            .accessibility_label(if connected {
                format!("{}: connected", connection.name)
            } else {
                format!("{label}: open Connections with its address filled in")
            })
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.present_connections(
                    Some(sovra_core::CatalogueKind::WebAddress),
                    false,
                    window,
                    cx,
                );
                shell.models().update(cx, |models, cx| {
                    models.service_name.update(cx, |input, cx| {
                        input.set_value(name.clone(), window, cx);
                    });
                    models.service_address.update(cx, |input, cx| {
                        input.set_value(address.clone(), window, cx);
                    });
                });
            }));
        (hint, button, connected)
    });
    if enabled {
        // Each button starts one of its skills in chat with a ready request. A board
        // plugin's own "set up" requests are left out: choosing the board does that.
        for (step, action) in plugin.actions.iter().enumerate() {
            if boards && action.skill.starts_with("set-up-") {
                continue;
            }
            let command = plugin.command(action);
            // Until the service is really ready, connecting (or starting its host)
            // is the one primary step. A plugin with no service keeps its first
            // action primary.
            let settled = match &host_face {
                Some(HostFace::Ready) => true,
                Some(_) => false,
                None => connect.as_ref().is_none_or(|face| face.2),
            };
            let primary = step == 0 && !boards && settled;
            let button = if primary {
                design::primary_button(("plugin-official-try", index), action.label, cx)
                    .icon(IconName::MessageCircle)
            } else if step == 0 && !boards {
                design::button(("plugin-official-try", index), action.label, cx)
                    .icon(IconName::MessageCircle)
            } else {
                design::button(
                    (
                        "plugin-official-action",
                        index * OFFICIAL_ACTION_SLOTS + step,
                    ),
                    action.label,
                    cx,
                )
            };
            actions = actions.child(
                button
                    .accessibility_label(format!("{}: start it in chat", action.label))
                    .disabled(busy)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.stage_skill(&command, action.prompt, window, cx);
                    })),
            );
        }
    } else if !boards {
        let (label, icon) = match (installing, installed.is_some()) {
            (true, _) => ("Installing…", IconName::LoaderCircle),
            (false, true) => ("Turn on", IconName::Play),
            (false, false) => ("Install", IconName::Download),
        };
        let install_id = id.clone();
        actions = actions.child(
            design::with_status_icon(
                design::primary_button(("plugin-official-install", index), label, cx),
                icon,
            )
            .accessibility_label(format!("{label} {title}"))
            .disabled(busy)
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.plugin_command(
                    PluginCommand::InstallOfficial {
                        id: install_id.clone(),
                    },
                    cx,
                );
            })),
        );
    }
    let mut steps = v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .pt(t.space.compact);
    if boards {
        steps = steps
            .child(caption("Which board do you have?", cx))
            .child(choices)
            .children(setup)
            .children(enabled.then(|| caption("Ask Sovra about your board", cx)));
    } else if enabled {
        if let Some(face) = host_face {
            match face {
                HostFace::Ready => {
                    if let Some((hint, button, _)) = connect {
                        steps = steps.child(caption(hint, cx)).child(row().child(button));
                    }
                }
                HostFace::Checking { words } => {
                    steps = steps.child(host_status(index, words, cx));
                }
                HostFace::Pending { words, action } => {
                    steps = steps.child(host_status(index, words, cx));
                    if let Some(action) = action {
                        steps =
                            steps.child(row().child(host_action(index, plugin, action, busy, cx)));
                    }
                }
            }
        } else if let Some((hint, button, _)) = connect {
            steps = steps.child(caption(hint, cx)).child(row().child(button));
        }
        steps = steps.child(caption("What you can do next", cx));
    }
    let actions = steps.child(actions.child(learn));
    // The long description is for deciding whether you want a plugin; once it is on,
    // the board choice or the next steps say it all.
    let describe = !enabled;

    card(cx)
        .id(("plugin-official-card", index))
        .test_support()
        .aria_label(format!(
            "{title}, made by Sovra, {}. {}",
            match (installed.is_some(), enabled) {
                (true, true) => "installed and on",
                (true, false) => "installed and off",
                (false, _) => "not installed",
            },
            plugin.summary
        ))
        .hover(|style| style.border_color(t.material_border_strong))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(tile(official_icon(plugin), t.tiles.categories[4], cx))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .whitespace_normal()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(title),
                )
                .child(pill("Made by Sovra", t.tiles.categories[1], cx))
                .children(status),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .max_w(t.layout.reading_width)
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(plugin.summary),
        )
        .children(describe.then_some(does))
        .children(
            [plugin.needs, plugin.good_to_know]
                .into_iter()
                .filter(|_| describe)
                .map(|note| {
                    div()
                        .w_full()
                        .min_w_0()
                        .max_w(t.layout.reading_width)
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(note)
                }),
        )
        .child(actions)
}

fn matches(entry: &PluginEntry, query: &str) -> bool {
    // An empty search box keeps everything and reads nothing.
    if query.is_empty() {
        return true;
    }
    [&entry.title, &entry.description, &entry.id]
        .iter()
        .any(|text| text.to_lowercase().contains(query))
}

fn installed_section(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let browser = &shell.plugins;
    let state = &browser.state;
    let total = state.library.installed.len() + usize::from(shell.voice.state.installed);
    let query = browser.search.read(cx).value().trim().to_lowercase();
    let installed: Vec<_> = state
        .library
        .installed
        .iter()
        .filter(|plugin| {
            matches(&plugin.entry, &query)
                && browser.open_after_approval.as_ref() != Some(&plugin.entry.id)
        })
        .collect();
    let last_page = installed.len().saturating_sub(1) / INSTALLED_PAGE_SIZE;
    let page = browser.installed_page.min(last_page);
    let mut section = v_flex()
        .id("plugin-installed")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(heading(
            "Your plugins",
            Some(total),
            "Turn a plugin on to let Sovra use its skills. Its skills then appear on the Skills page.",
            cx,
        ));
    // Worth searching only once the list is longer than a glance.
    if total > 3 || state.catalog.is_some() {
        section = section.child(
            div().w_full().max_w(t.layout.reading_width).child(
                Input::new(&browser.search)
                    .id("plugin-search")
                    .aria_label("Find a plugin on this page by name or words"),
            ),
        );
    }
    if total == 0 {
        return section.child(empty_state(state.busy, cx));
    }
    let voice_matches = shell.voice.state.installed
        && (query.is_empty()
            || "voice speak microphone read aloud whisper kokoro".contains(&query));
    if voice_matches {
        let enabled = shell.voice.state.enabled;
        section = section.child(
            h_flex()
                .id("plugin-installed-voice")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    div()
                        .min_w_0()
                        .sovra_text(TextRole::Body, cx)
                        .child(if enabled {
                            "Voice · On · Made by Sovra"
                        } else {
                            "Voice · Off · Made by Sovra"
                        }),
                )
                .child(
                    design::button(
                        "plugin-voice-toggle",
                        if enabled {
                            "Turn off Voice"
                        } else {
                            "Turn on Voice"
                        },
                        cx,
                    )
                    .disabled(shell.voice.state.can_retry)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.voice_command(
                            sovra_core::voice::VoiceCommand::SetEnabled(!enabled),
                            cx,
                        );
                    })),
                )
                .child(
                    design::button("plugin-voice-manage", "Voice settings above", cx)
                        .ghost()
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.plugins.scroll.set_offset(gpui_kit::Point::default());
                            cx.notify();
                        })),
                ),
        );
    }
    if installed.is_empty() && !voice_matches && browser.open_after_approval.is_none() {
        section = section.child(
            div()
                .id("plugin-no-match")
                .test_support()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child("None of your plugins match. Clear the search box to see them all."),
        );
    }
    for (index, plugin) in installed
        .iter()
        .skip(page * INSTALLED_PAGE_SIZE)
        .take(INSTALLED_PAGE_SIZE)
        .enumerate()
    {
        let index = index + usize::from(browser.open_after_approval.is_some());
        section = section.child(plugin_card(index, plugin, shell, cx));
    }
    if last_page > 0 {
        section = section.child(
            h_flex()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::button("plugin-installed-previous", "Previous plugins", cx)
                        .disabled(page == 0)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.plugins.installed_page = page.saturating_sub(1);
                            cx.notify();
                        })),
                )
                .child(
                    design::button("plugin-installed-next", "More plugins", cx)
                        .disabled(page == last_page)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.plugins.installed_page = page + 1;
                            cx.notify();
                        })),
                ),
        );
    }
    section
}

/// First visit: say what a plugin is and offer one safe plugin to try.
fn empty_state(busy: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    card(cx)
        .id("plugin-empty")
        .test_support()
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(tile(IconName::Puzzle, t.tiles.categories[0], cx))
                .child(
                    div()
                        .min_w_0()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("No plugins yet"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .max_w(t.layout.reading_width)
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child("Try the example plugin to see how plugins work. It adds one skill that helps you write a thank-you note. You can remove it again at any time."),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.small)
                .pt(t.space.compact)
                .child(
                    design::primary_button("plugin-add-example", "Add the example plugin", cx)
                        .icon(IconName::Sparkles)
                        .disabled(busy)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.plugin_command(
                                PluginCommand::AddFromGitHub {
                                    address: PLUGIN_TEMPLATE.into(),
                                },
                                cx,
                            );
                        })),
                ),
        )
}

fn plugin_card(
    index: usize,
    plugin: &InstalledPlugin,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let browser = &shell.plugins;
    let t = design::tokens(cx);
    let state = &browser.state;
    let busy = state.busy;
    let title = display_title(plugin);
    let enabled = plugin.enabled;
    let id = plugin.entry.id.clone();
    let confirming = browser.confirm_remove.as_deref() == Some(id.as_str());
    let details = state
        .details
        .as_ref()
        .filter(|(shown, _)| *shown == id)
        .map(|(_, package)| package);
    let update = state
        .update
        .as_ref()
        .filter(|(shown, _)| *shown == id)
        .map(|(_, changes)| changes);
    let (icon, tone) = if plugin.github.is_some() {
        (IconName::Code, t.tiles.categories[1])
    } else {
        (IconName::LibraryBig, t.tiles.categories[5])
    };
    let status = if enabled {
        pill("On", t.tiles.categories[2], cx)
    } else {
        pill("Off", t.tiles.neutral, cx)
    };

    let toggle_id = id.clone();
    let has_code = matches!(
        plugin.entry.api_version,
        CODE_API_VERSION | WORKSPACE_API_VERSION
    );
    let approving = browser.confirm_code.as_deref() == Some(id.as_str());
    let toggle_label = if enabled { "Turn off" } else { "Turn on" };
    let toggle = if enabled {
        design::button(("plugin-toggle", index), toggle_label, cx)
    } else {
        design::primary_button(("plugin-toggle", index), toggle_label, cx)
    }
    .small()
    .accessibility_label(format!("{toggle_label} {title}"))
    .disabled(busy || approving)
    .on_click(cx.listener(move |shell, _, _, cx| {
        if has_code && !enabled {
            // Show what the code can reach first; `plugin_command` clears the
            // question, so it is asked after the details are requested.
            shell.plugin_command(
                PluginCommand::Inspect {
                    id: toggle_id.clone(),
                },
                cx,
            );
            shell.plugins.confirm_code = Some(toggle_id.clone());
            cx.notify();
        } else {
            shell.plugin_command(
                PluginCommand::SetEnabled {
                    id: toggle_id.clone(),
                    enabled: !enabled,
                },
                cx,
            );
        }
    }));

    let detail_id = id.clone();
    let open = details.is_some();
    let details_button = design::button(
        ("plugin-details", index),
        if open {
            "Hide what's included"
        } else {
            "What's included"
        },
        cx,
    )
    .small()
    .icon(if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    })
    .disabled(busy)
    .accessibility_label(if open {
        format!("Hide what's included in {title}")
    } else {
        format!("What's included in {title}")
    })
    .on_click(cx.listener(move |shell, _, _, cx| {
        if open {
            shell.plugins.state.details = None;
            cx.notify();
        } else {
            shell.plugin_command(
                PluginCommand::Inspect {
                    id: detail_id.clone(),
                },
                cx,
            );
        }
    }));

    let remove_id = id.clone();
    let remove = design::button(
        ("plugin-remove", index),
        if confirming {
            "Click again to remove"
        } else {
            "Remove"
        },
        cx,
    )
    .small()
    .ghost()
    .icon(IconName::Trash)
    .disabled(busy)
    .accessibility_label(if confirming {
        format!("Confirm removing {title}")
    } else {
        format!("Remove {title}")
    })
    .on_click(cx.listener(move |shell, _, _, cx| {
        if shell.plugins.confirm_remove.as_ref() == Some(&remove_id) {
            shell.plugin_command(
                PluginCommand::Remove {
                    id: remove_id.clone(),
                },
                cx,
            );
        } else {
            if !open {
                shell.plugin_command(
                    PluginCommand::Inspect {
                        id: remove_id.clone(),
                    },
                    cx,
                );
            }
            shell.plugins.confirm_remove = Some(remove_id.clone());
            cx.notify();
        }
    }));

    let mut actions = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .pt(t.space.compact)
        .child(toggle)
        .children((!confirming).then_some(details_button));
    if plugin.entry.api_version == WORKSPACE_API_VERSION {
        let open_id = id.clone();
        actions = actions.child(
            design::primary_button(("plugin-workspace-open", index), "Open workspace", cx)
                .small()
                .disabled(busy || !enabled)
                .accessibility_label(format!("Open {title} workspace"))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.open_plugin_workspace(open_id.clone(), cx);
                })),
        );
    }
    if plugin.github.is_some() || WorkspaceExample::for_url(&plugin.entry.package_url).is_some() {
        let update_id = id.clone();
        actions = actions.child(
            design::button(("plugin-check-update", index), "Check for update", cx)
                .small()
                .disabled(busy)
                .accessibility_label(format!("Check for an update to {title}"))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.plugin_command(
                        PluginCommand::CheckForUpdate {
                            id: update_id.clone(),
                        },
                        cx,
                    );
                })),
        );
    }
    actions = actions.child(remove);

    let mut card = card(cx)
        .id(("plugin-card", index))
        .test_support()
        .aria_label(format!(
            "{title}, {}. {}",
            if enabled { "on" } else { "off" },
            source(plugin)
        ))
        .hover(|style| style.border_color(t.material_border_strong))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(tile(icon, tone, cx))
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(title.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(source(plugin)),
                        ),
                )
                .children(has_code.then(|| pill("Tools", t.tiles.categories[4], cx)))
                .child(status),
        );
    if !plugin.entry.description.trim().is_empty() {
        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(plugin.entry.description.clone()),
        );
    }
    card = card.child(actions);
    if confirming {
        card = card.child(
            div()
                .id(("plugin-remove-warning", index))
                .test_support()
                .w_full()
                .min_w_0()
                .p(t.space.small)
                .rounded(t.radius.input)
                .bg(t.tiles.categories[3].background)
                .text_color(t.tiles.categories[3].foreground)
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .child(
                    "Removing deletes the plugin and its skills on this computer. Review any changes you made with it before you confirm.",
                ),
        ).child(cleanup::review(index, plugin, details, shell, cx));
    } else if approving {
        card = card.child(approval(
            index,
            &id,
            &plugin.entry.sha256,
            &title,
            details,
            busy,
            cx,
        ));
    } else if let Some(package) = details {
        card = card.child(included(index, package, enabled, busy, cx));
    }
    if let Some(changes) = update {
        card = card.child(update_review(&id, &title, changes, enabled, busy, cx));
    }
    card
}

/// The question before a plugin's code may run: what it adds and what it can reach.
fn approval(
    index: usize,
    id: &str,
    // A library reload clears shown details, so this is the package on screen.
    package_sha256: &str,
    title: &str,
    package: Option<&PluginPackage>,
    busy: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let code = package.and_then(|package| package.code.as_ref());
    let workspace = package.and_then(|package| package.workspace.as_ref());
    // Read in full by screen readers: the question, what it can reach and its tools.
    let mut spoken = code.map_or_else(
        || {
            if workspace.is_some() {
                format!("Allow {title} to open its interactive workspace?")
            } else {
                format!("Allow {title} to run its own code? Checking what it can do.")
            }
        },
        |code| {
            format!(
                "Allow {title} to run its own code? {} Tools: {}.",
                code.access_summary(),
                code.tools
                    .iter()
                    .map(|tool| tool.title.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
    );
    if let Some(manifest) = package.and_then(|package| package.dependencies.as_ref()) {
        for dependency in &manifest.dependencies {
            spoken.push_str(&format!(
                " Includes required plugin: {}",
                dependency.permission_summary()
            ));
        }
    }
    if workspace.is_some() {
        spoken.push_str(" Opens an interactive workspace and saves its own data on this computer.");
    }
    let mut panel = v_flex()
        .id(("plugin-code-approval", index))
        .test_support()
        .aria_label(spoken)
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(format!("Allow {title} to run its own code?")),
        );
    match code {
        Some(code) => {
            panel = panel.child(access_line(code, cx));
            for tool in &code.tools {
                panel = panel.child(tool_row(&tool.title, &tool.description, cx));
            }
        }
        None if workspace.is_none() => {
            panel = panel.child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("Checking what this plugin can do…"),
            );
        }
        None => {}
    }
    if let Some(workspace) = workspace {
        panel = panel.child(tool_row(&workspace.manifest.title, &workspace.manifest.description, cx))
            .child(div().w_full().min_w_0().whitespace_normal().sovra_text(TextRole::Caption, cx)
                .child("Opens an interactive workspace. It can save its own data on this computer. Internet access is limited to the tools listed above; it cannot read your accounts or other workspaces."));
    }
    if let Some(manifest) = package.and_then(|package| package.dependencies.as_ref()) {
        for dependency in &manifest.dependencies {
            panel = panel.child(tool_row(
                "Included automatically",
                &dependency.permission_summary(),
                cx,
            ));
        }
    }
    let allow_id = id.to_owned();
    let allow_sha256 = package_sha256.to_owned();
    panel.child(
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .pt(t.space.compact)
            .child(
                design::primary_button(("plugin-code-allow", index), "Allow and turn on", cx)
                    .small()
                    .icon(IconName::Lock)
                    // Only once the person can read what they are allowing.
                    .disabled(busy || (code.is_none() && workspace.is_none()))
                    .accessibility_label(format!("Allow {title} to run its code and turn it on"))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.plugin_command(
                            PluginCommand::AllowCode {
                                id: allow_id.clone(),
                                package_sha256: allow_sha256.clone(),
                            },
                            cx,
                        );
                    })),
            )
            .child(
                design::button(("plugin-code-cancel", index), "Cancel", cx)
                    .small()
                    .accessibility_label(format!("Keep {title} off"))
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.plugins.confirm_code = None;
                        shell.plugins.open_after_approval = None;
                        shell.plugins.state.details = None;
                        cx.notify();
                    })),
            ),
    )
}

/// One line saying what the plugin's code can reach.
fn access_line(code: &sovra_core::plugins::PluginCode, cx: &Context<Shell>) -> Div {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(
            Icon::new(if code.network.is_empty() {
                IconName::Lock
            } else {
                IconName::Globe
            })
            .flex_shrink_0()
            .size(t.layout.icon_small)
            .text_color(t.text_secondary),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .child(code.access_summary()),
        )
}

fn tool_row(title: &str, description: &str, cx: &Context<Shell>) -> Div {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(
            Icon::new(IconName::Wrench)
                .flex_shrink_0()
                .size(t.layout.icon_small)
                .text_color(t.text_secondary),
        )
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(description.to_owned()),
                ),
        )
}

/// The skills and suggested connections inside one plugin, shown in its card.
fn included(
    index: usize,
    package: &PluginPackage,
    enabled: bool,
    busy: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut panel = v_flex()
        .id(("plugin-included", index))
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .children((!package.skills.is_empty()).then(|| {
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(match package.skills.len() {
                    1 => "1 skill".to_owned(),
                    count => format!("{count} skills"),
                })
        }));
    for skill in &package.skills {
        let files = match skill.resources.len() {
            0 => String::new(),
            1 => " Comes with 1 file it can read.".to_owned(),
            count => format!(" Comes with {count} files it can read."),
        };
        panel = panel.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    Icon::new(IconName::BookOpen)
                        .flex_shrink_0()
                        .size(t.layout.icon_small)
                        .text_color(t.text_secondary),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(skill.title.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(format!("{}{files}", skill.description)),
                        ),
                ),
        );
    }
    if let Some(code) = &package.code {
        panel = panel
            .child(
                div()
                    .pt(t.space.compact)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(match code.tools.len() {
                        1 => "1 tool, from the plugin's own code".to_owned(),
                        count => format!("{count} tools, from the plugin's own code"),
                    }),
            )
            .child(access_line(code, cx));
        for tool in &code.tools {
            panel = panel.child(tool_row(&tool.title, &tool.description, cx));
        }
    }
    if !package.services.is_empty() {
        panel = panel.child(
            div()
                .pt(t.space.compact)
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("Suggested connections"),
        );
    }
    for (index, service) in package.services.iter().enumerate() {
        let name = service.name.clone();
        let address = service.address.clone();
        panel = panel.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    Icon::new(IconName::Plug)
                        .flex_shrink_0()
                        .size(t.layout.icon_small)
                        .text_color(t.text_secondary),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .flex_basis(relative(0.5))
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(address.clone()),
                        ),
                )
                .child(
                    design::button(("plugin-service", index), "Set up connection", cx)
                        .small()
                        .disabled(!enabled || busy)
                        .accessibility_label(format!("Set up {}", service.name))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.present_connections(
                                Some(sovra_core::CatalogueKind::WebAddress),
                                false,
                                window,
                                cx,
                            );
                            shell.models().update(cx, |models, cx| {
                                models.service_name.update(cx, |input, cx| {
                                    input.set_value(name.clone(), window, cx);
                                });
                                models.service_address.update(cx, |input, cx| {
                                    input.set_value(address.clone(), window, cx);
                                });
                            });
                        })),
                ),
        );
    }
    let footer = match (enabled, package.services.is_empty()) {
        (false, true) => Some("Turn the plugin on to use it."),
        (false, false) => Some(
            "Turn the plugin on to use it and set up its connections. Connections are set up separately, in Connections.",
        ),
        (true, false) => Some(
            "Connections are set up separately. To stop a connected service, turn it off in Connections.",
        ),
        (true, true) => None,
    };
    panel.children(footer.map(|text| {
        div()
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Caption, cx)
            .text_color(t.text_secondary)
            .child(text)
    }))
}

/// Shows what an update would change, so nothing new reaches a helper unseen.
fn update_review(
    id: &str,
    title: &str,
    changes: &PluginChanges,
    enabled: bool,
    busy: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut lines = Vec::new();
    for (label, names) in [
        ("New skill", &changes.added),
        ("Changed skill", &changes.changed),
        ("Removed skill", &changes.removed),
        ("New suggested connection", &changes.connections_added),
        ("Removed suggested connection", &changes.connections_removed),
        ("New tool", &changes.code.tools_added),
        ("Removed tool", &changes.code.tools_removed),
        ("Can now contact", &changes.code.network_added),
        ("No longer contacts", &changes.code.network_removed),
    ] {
        lines.extend(names.iter().map(|name| format!("{label}: {name}")));
    }
    if changes.dependencies_changed {
        lines.push("Its required plugins have changed. Review the combined permissions before turning it on again.".into());
    }
    let code = &changes.code;
    if code.code_added {
        lines.push("It now brings its own code, which runs in a sealed box.".into());
    } else if code.code_removed {
        lines.push("It no longer brings any code.".into());
    } else if code.code_changed {
        lines.push("Its code has changed.".into());
    }
    match changes.workspace {
        sovra_core::plugins::WorkspaceChanges::Added => {
            lines.push("It adds an interactive workspace.".into());
        }
        sovra_core::plugins::WorkspaceChanges::Removed => {
            lines
                .push("It removes its interactive workspace. Saved workspace data is kept.".into());
        }
        sovra_core::plugins::WorkspaceChanges::Updated {
            data_version_changed,
        } => {
            lines.push("Its interactive workspace has changed.".into());
            if data_version_changed {
                lines.push(
                    "It starts a new set of workspace data. The previous version's data is kept."
                        .into(),
                );
            }
        }
        sovra_core::plugins::WorkspaceChanges::Unchanged => {}
    }
    if enabled && changes.needs_approval() {
        lines.push(
            "Updating turns this plugin off, because its code would be able to do something new. Turn it on again to allow that."
                .into(),
        );
    }
    if lines.is_empty() {
        lines.push("Only files Sovra doesn't use have changed.".into());
    }
    lines.extend(
        changes
            .left_out
            .iter()
            .map(|reason| format!("Can't be added: {reason}")),
    );
    let mut review = v_flex()
        .id("plugin-update-review")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(
            div()
                .sovra_text(TextRole::Body, cx)
                .child("A newer version is ready"),
        );
    for line in lines {
        review = review.child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .child(line),
        );
    }
    let apply_id = id.to_owned();
    review.child(
        h_flex()
            .flex_wrap()
            .gap(t.space.small)
            .pt(t.space.compact)
            .child(
                design::primary_button("plugin-apply-update", "Update", cx)
                    .small()
                    .disabled(busy)
                    .accessibility_label(format!("Update {title}"))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.plugin_command(
                            PluginCommand::ApplyUpdate {
                                id: apply_id.clone(),
                            },
                            cx,
                        );
                    })),
            )
            .child(
                design::button("plugin-skip-update", "Not now", cx)
                    .small()
                    .disabled(busy)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.plugins.state.update = None;
                        cx.notify();
                    })),
            ),
    )
}

/// The two ways to add a plugin, plus where to start making one.
fn add_section(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let browser = &shell.plugins;
    let busy = browser.state.busy;
    let github = card(cx)
        .id("plugin-add-github")
        .test_support()
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(tile(IconName::Code, t.tiles.categories[1], cx))
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("From GitHub"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("Paste a repository's address. Sovra adds its skills and suggested connections exactly as they are now."),
        )
        .child(
            Input::new(&browser.github)
                .id("plugin-github-address")
                .aria_label("GitHub repository address"),
        )
        .child(
            design::primary_button("plugin-github-add", "Add from GitHub", cx)
                .self_start()
                .icon(IconName::Plus)
                .disabled(busy)
                .on_click(cx.listener(|shell, _, _, cx| {
                    let address = shell.plugins.github.read(cx).value().trim().to_owned();
                    shell.plugin_command(PluginCommand::AddFromGitHub { address }, cx);
                })),
        );
    let catalog = card(cx)
        .id("plugin-add-catalog")
        .test_support()
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(tile(IconName::LibraryBig, t.tiles.categories[5], cx))
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("From a catalog"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("A catalog is a list of plugins a publisher shares on their website. Paste its address to see what it offers."),
        )
        .child(
            Input::new(&browser.url)
                .id("plugin-catalog-url")
                .aria_label("Plugin catalog address"),
        )
        .child(
            design::button("plugin-browse", "Load catalog", cx)
                .self_start()
                .disabled(busy)
                .on_click(cx.listener(|shell, _, _, cx| {
                    let browser = &shell.plugins;
                    let typed = browser.url.read(cx).value();
                    let url = if typed.trim().is_empty() {
                        browser.state.library.catalog_url.clone().unwrap_or_default()
                    } else {
                        typed.trim().to_owned()
                    };
                    shell.plugin_command(PluginCommand::Browse { url }, cx);
                })),
        )
        .children(browser.state.library.catalog_url.as_ref().map(|url| {
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(format!(
                    "Last used: {url}. Leave the box empty to load it again."
                ))
        }));
    let side_by_side = browser.width_class.fits_detail_pane();
    let ways = if side_by_side {
        h_flex()
            .w_full()
            .min_w_0()
            .items_stretch()
            .gap(t.space.medium)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_basis(relative(0.))
                    .min_w_0()
                    .child(github),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_basis(relative(0.))
                    .min_w_0()
                    .child(catalog),
            )
    } else {
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(github)
            .child(catalog)
    };
    v_flex()
        .id("plugin-add")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(heading(
            "Add a plugin",
            None,
            "Only add plugins from people you trust. Nothing in a plugin is run on your computer.",
            cx,
        ))
        .child(ways)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(
                            "Want to share your own skills? Start from the free plugin template.",
                        ),
                )
                .child(
                    design::button("plugin-template-link", "Open the plugin template", cx)
                        .small()
                        .ghost()
                        .icon(IconName::ExternalLink)
                        .on_click(|_, _, cx| cx.open_url(PLUGIN_TEMPLATE)),
                ),
        )
}

/// One page of a loaded catalog.
fn catalog_section(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let browser = &shell.plugins;
    let state = &browser.state;
    let catalog = state.catalog.as_ref()?;
    let busy = state.busy;
    let query = browser.search.read(cx).value().trim().to_lowercase();
    let entries: Vec<_> = catalog
        .plugins
        .iter()
        .filter(|entry| matches(entry, &query))
        .collect();
    let mut section = v_flex()
        .id("plugin-catalog")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(heading(
            "Available from this catalog",
            Some(entries.len()),
            "Adding a plugin downloads it switched off. Turn it on in Your plugins.",
            cx,
        ));
    let mine: std::collections::HashMap<&str, _> = state
        .library
        .installed
        .iter()
        .map(|plugin| (plugin.entry.id.as_str(), plugin))
        .collect();
    for (index, entry) in entries.into_iter().enumerate() {
        let installed = mine.get(entry.id.as_str()).copied();
        let same = installed.is_some_and(|plugin| plugin.entry.sha256 == entry.sha256);
        let compatible = entry.api_version == 1;
        let id = entry.id.clone();
        let label = if !compatible {
            "Needs a newer Sovra"
        } else if same {
            "Added"
        } else if installed.is_some() {
            "Update"
        } else {
            "Add"
        };
        let action = if same || !compatible {
            design::button(("plugin-install", index), label, cx)
        } else {
            design::primary_button(("plugin-install", index), label, cx)
        };
        section = section.child(
            card(cx)
                .id(("plugin-catalog-entry", index))
                .test_support()
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(tile(IconName::Puzzle, t.tiles.categories[0], cx))
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .sovra_text(TextRole::SectionTitle, cx)
                                        .child(entry.title.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .sovra_text(TextRole::Caption, cx)
                                        .text_color(t.text_secondary)
                                        .child(format!("Version {}", entry.version)),
                                ),
                        )
                        .children(same.then(|| pill("Added", t.tiles.categories[2], cx))),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .text_color(t.text_secondary)
                        .child(entry.description.clone()),
                )
                .child(
                    action
                        .small()
                        .self_start()
                        .icon(IconName::Download)
                        .disabled(busy || same || !compatible)
                        .accessibility_label(format!("{label} {}", entry.title))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.plugin_command(PluginCommand::Install { id: id.clone() }, cx);
                        })),
                ),
        );
    }
    section = section.child(
        h_flex()
            .flex_wrap()
            .gap(t.space.small)
            .child(
                design::button("plugin-catalog-previous", "Previous page", cx)
                    .disabled(busy || catalog.previous.is_none())
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.plugin_command(PluginCommand::PreviousPage, cx);
                    })),
            )
            .child(
                design::button("plugin-catalog-next", "Next page", cx)
                    .disabled(busy || catalog.next.is_none())
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.plugin_command(PluginCommand::NextPage, cx);
                    })),
            ),
    );
    Some(section.into_any_element())
}
