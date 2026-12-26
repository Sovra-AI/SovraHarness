//! The Plugins page: the plugins you have as cards, ways to add one, and a catalog's
//! listing. Everything it changes goes through `PluginCommand`; it never runs a package.
//! A plugin that brings code is turned on only after its card has shown what the
//! code can reach and the person has chosen **Allow and turn on**.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, relative,
};
use sovra_core::{
    Command,
    mcp::{McpCommand, McpPhase},
    plugins::{
        CODE_API_VERSION, InstalledPlugin, LocalStep, OFFICIAL_PLUGINS, OfficialPlugin,
        PLUGIN_SAFETY_GUIDE, PLUGIN_TEMPLATE, PluginChanges, PluginCommand, PluginEntry,
        PluginEvent, PluginPackage, PluginState, WORKSPACE_API_VERSION, WorkspaceCommand,
        WorkspaceEvent, WorkspaceExample, local_readiness, official_plugin, source_folder,
    },
};

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole},
    shell::Shell,
    skill_library::{columns, grid, tile},
};

const INSTALLED_PAGE_SIZE: usize = 20;
/// Room for each official plugin's action buttons in one ID range.
const OFFICIAL_ACTION_SLOTS: usize = 8;
mod board_setup;
mod cleanup;

/// Where the last message is shown. The two **Add a plugin** cards sit at the
/// bottom of a long page, so a message about them is shown inside that card: at
/// the top of the page it would be off-screen and the button would seem to do nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NoticeSpot {
    Page,
    GitHub,
    Catalog,
}

#[derive(Clone)]
enum WorkspaceExit {
    Back,
    Reopen,
    Switch(String),
}

/// A short pop-up about adding a plugin, seen wherever the person is in Sovra.
pub(crate) struct PluginToast {
    title: String,
    message: String,
    problem: bool,
}

/// Shows a [`PluginToast`]; clicking it opens Your plugins.
pub(crate) fn show_toast(
    shell: gpui_kit::WeakEntity<Shell>,
    toast: PluginToast,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    use gpui_kit::component::{WindowExt as _, notification::Notification};
    let note = if toast.problem {
        Notification::error(toast.message).autohide(false)
    } else {
        Notification::success(toast.message)
    };
    let note = note.title(toast.title).on_click(move |_, _, cx| {
        let _ = shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Plugins, cx);
            shell.plugins.filter = PluginFilter::Yours;
            cx.notify();
        });
    });
    window.push_notification(note, cx);
}

/// How a plugin being added is named while it is added: `owner/name` or the folder.
fn add_label(command: &PluginCommand) -> Option<String> {
    match command {
        PluginCommand::AddFromGitHub { address } => Some(
            sovra_core::plugins::GitHubRepository::parse_install(address).map_or_else(
                |_| address.trim().to_owned(),
                |(repository, _)| format!("{}/{}", repository.owner, repository.name),
            ),
        ),
        PluginCommand::AddFromFolder { directory } => Some(directory.file_name().map_or_else(
            || directory.display().to_string(),
            |name| format!("the folder {}", name.to_string_lossy()),
        )),
        PluginCommand::Browse { .. }
        | PluginCommand::Install { .. }
        | PluginCommand::NextPage
        | PluginCommand::PreviousPage
        | PluginCommand::Inspect { .. }
        | PluginCommand::SetEnabled { .. }
        | PluginCommand::InstallOfficial { .. }
        | PluginCommand::CheckForUpdate { .. }
        | PluginCommand::ApplyUpdate { .. }
        | PluginCommand::Remove { .. }
        | PluginCommand::InstallExample(_)
        | PluginCommand::Workspace(_)
        | PluginCommand::AllowCode { .. } => None,
    }
}

pub(crate) struct PluginBrowser {
    pub(crate) workspace: Option<(String, Entity<crate::plugin_workspace::WorkspaceView>)>,
    workspace_opening: Option<(String, u64)>,
    next_workspace_open: u64,
    workspace_exit: Option<WorkspaceExit>,
    workspace_leaving: Task<()>,
    open_after_approval: Option<String>,
    scroll: gpui_kit::ScrollHandle,
    pub(crate) state: PluginState,
    url: Entity<InputState>,
    github: Entity<InputState>,
    search: Entity<InputState>,
    installed_page: usize,
    notice_spot: NoticeSpot,
    /// The plugin whose **Remove** was pressed once; a second press removes it.
    confirm_remove: Option<String>,
    /// The code plugin whose **Turn on** was pressed; it turns on only after the
    /// person has seen what its code can reach and allowed it.
    confirm_code: Option<String>,
    /// The official plugin whose **Install** is running, so only its button says so.
    installing: Option<String>,
    start_after_install: Option<String>,
    /// The page column's width, so cards sit side by side only when that column is wide.
    width_class: design::WidthClass,
    /// Which tab is open: Made by Sovra or Your plugins.
    filter: PluginFilter,
    /// The ways to add a plugin are open under Your plugins.
    adding: bool,
    /// The installed Sovra plugin whose card shows its full controls instead.
    managing: Option<String>,
    /// The plugin of your own being added (`owner/name` or the folder's name),
    /// so its progress, result and any problem are told in its own words.
    pending_add: Option<String>,
    /// The plugin just added, listed first so its one-click Turn on is in view.
    just_added: Option<String>,
    /// A pop-up waiting for the window: the result of adding a plugin.
    pub(crate) toast: Option<PluginToast>,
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
    /// The open "Choose folder" dialog for adding a plugin from this computer.
    folder_picker: Option<Task<()>>,
    /// The Sovra Chrome plugin finished setup.
    chrome_ready: bool,
    /// Last reported Chrome setup status, for in-chat AG-UI connector cards.
    pub(crate) chrome_status: Option<sovra_core::chrome_helper::ChromeStatus>,
    /// The one install action is running.
    pub(crate) chrome_installing: bool,
    /// The last sentence from that install. Empty until it reports.
    chrome_note: Option<String>,
    _search: Subscription,
    _board_model: Subscription,
    _github: Subscription,
    _url: Subscription,
}

impl PluginBrowser {
    pub(crate) fn workspace_confirmation_open(&self) -> bool {
        self.workspace_exit.is_some()
    }

    pub(crate) fn note_chrome(&mut self, status: &sovra_core::chrome_helper::ChromeStatus) {
        self.chrome_installing = false;
        self.chrome_ready = status.gap == sovra_core::chrome_helper::SetupGap::Ready;
        self.chrome_status = Some(status.clone());
        self.chrome_note = Some(status.guide.clone());
    }

    /// The Plugins card and `/install-chrome-plugin` share this one start.
    pub(crate) fn begin_chrome_install(&mut self) {
        self.chrome_installing = true;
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
        let github = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://github.com/owner/repository")
        });
        // Enter in an address box does what its button does, as people expect after pasting.
        let github_subscription = cx.subscribe(&github, |shell, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                shell.add_from_github(cx);
            }
        });
        let url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://publisher.github.io/plugins/catalog.json")
        });
        let url_subscription = cx.subscribe(&url, |shell, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                shell.load_catalog(cx);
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
            workspace_leaving: Task::ready(()),
            open_after_approval: None,
            scroll: gpui_kit::ScrollHandle::new(),
            state: PluginState::default(),
            url,
            github,
            search,
            installed_page: 0,
            notice_spot: NoticeSpot::Page,
            confirm_remove: None,
            confirm_code: None,
            installing: None,
            start_after_install: None,
            width_class: design::WidthClass::Compact,
            filter: PluginFilter::Official,
            adding: false,
            managing: None,
            pending_add: None,
            just_added: None,
            toast: None,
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
            folder_picker: None,
            chrome_ready: false,
            chrome_status: None,
            chrome_installing: false,
            chrome_note: None,
            _search: subscription,
            _board_model: board_model_subscription,
            _github: github_subscription,
            _url: url_subscription,
        }
    }
}

impl Shell {
    pub(crate) fn development_workspace(
        &self,
    ) -> Option<Entity<crate::plugin_workspace::WorkspaceView>> {
        if let Some(screen) = self.development_screen() {
            return Some(screen);
        }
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

    /// Closes the open page with its window and says which plugin it was.
    pub(crate) fn take_plugin_workspace(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let open = self.plugins.workspace.as_ref().map(|(id, page)| {
            page.update(cx, |page, _| page.close_page());
            id.clone()
        });
        let opening = self.plugins.workspace_opening.as_ref();
        let id = open.or_else(|| opening.map(|(id, _)| id.clone()))?;
        self.close_plugin_workspace();
        Some(id)
    }

    /// Opens that page again in a new window, on whichever tab the person was.
    pub(crate) fn reopen_plugin_workspace(&mut self, id: String, cx: &mut Context<Self>) {
        // Signed out meanwhile, or opened by something else already.
        if self.state.route != sovra_core::ScreenRoute::MainWorkspace
            || self.plugins.workspace_opening.is_some()
        {
            return;
        }
        let tab = self.state.active_tab;
        self.start_plugin_workspace(id, cx);
        if tab != sovra_core::NavTab::Plugins {
            self.select_tab(tab, cx);
        }
    }

    pub(crate) fn observe_workspace_install(
        &mut self,
        event: &PluginEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.plugins.start_after_install.as_ref() {
            let ready = matches!(event, PluginEvent::Loaded(library)
                if official_plugin(id)
                    .and_then(|plugin| plugin.installed_in(library).ok().flatten())
                    .is_some_and(|item| item.enabled));
            if ready {
                if let Some(id) = self.plugins.start_after_install.take()
                    && let Some(plugin) = official_plugin(&id)
                    && let Some(connection) = plugin
                        .connection
                        .filter(|connection| connection.host.is_some())
                {
                    let _ =
                        cx.global::<RuntimeClient>()
                            .0
                            .send(Command::Mcp(McpCommand::Connect {
                                name: connection.name.into(),
                                address: connection.address.into(),
                                secret: None,
                            }));
                }
            } else if matches!(event, PluginEvent::Error(_) | PluginEvent::Removed { .. }) {
                self.plugins.start_after_install = None;
            }
        }
        if let Some(label) = self.plugins.pending_add.clone() {
            match event {
                PluginEvent::Added {
                    id,
                    package,
                    enabled,
                    ..
                } => {
                    // A plugin the person added themselves: close the forms, show it
                    // first, and make turning it on one click.
                    self.plugins.pending_add = None;
                    self.plugins.adding = false;
                    self.plugins.filter = PluginFilter::Yours;
                    self.plugins.just_added = Some(id.clone());
                    self.plugins.installed_page = 0;
                    self.plugins.scroll.set_offset(gpui_kit::Point::default());
                    if !enabled && package.code.is_some() {
                        self.plugins.confirm_code = Some(id.clone());
                    }
                    self.plugins.toast = Some(PluginToast {
                        title: format!("Added {}", package.title),
                        message: if *enabled {
                            "It's on and ready in chat.".into()
                        } else {
                            "It's in Your plugins. One click on Turn on and it's ready.".into()
                        },
                        problem: false,
                    });
                }
                PluginEvent::Error(message) => {
                    self.plugins.pending_add = None;
                    self.plugins.toast = Some(PluginToast {
                        title: format!("Couldn't add {label}"),
                        message: message.clone(),
                        problem: true,
                    });
                }
                PluginEvent::Workspace(_)
                | PluginEvent::Loaded(_)
                | PluginEvent::Catalog { .. }
                | PluginEvent::Details { .. }
                | PluginEvent::UpdateReady { .. }
                | PluginEvent::UpToDate { .. }
                | PluginEvent::Removed { .. }
                | PluginEvent::Busy => {}
            }
        }
        match event {
            PluginEvent::Added {
                id,
                package,
                enabled: false,
                ..
            } if package.workspace.is_some() => {
                self.plugins.open_after_approval = Some(id.clone());
                self.plugins.confirm_code = Some(id.clone());
                self.plugins.notice_spot = NoticeSpot::Page;
                self.plugins.scroll.set_offset(gpui_kit::Point::default());
            }
            PluginEvent::Added { id, .. } if self.plugins.notice_spot == NoticeSpot::GitHub => {
                self.plugins.just_added = Some(id.clone());
                self.plugins.notice_spot = NoticeSpot::Page;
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
                // Reloading the list forgets what a new plugin's code can reach;
                // ask again so its Allow and turn on stays a single click.
                if let Some(id) = self.plugins.confirm_code.clone()
                    && self.plugins.state.details.is_none()
                    && library
                        .installed
                        .iter()
                        .any(|plugin| plugin.entry.id == id && !plugin.enabled)
                {
                    let said = self.plugins.state.notice.clone();
                    self.plugin_command(PluginCommand::Inspect { id: id.clone() }, cx);
                    self.plugins.confirm_code = Some(id);
                    self.plugins.state.notice = said;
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
                self.leave_workspace(WorkspaceExit::Switch(id), cx);
            }
            self.select_tab(sovra_core::NavTab::Plugins, cx);
            cx.notify();
            return;
        }
        self.start_plugin_workspace(id, cx);
    }

    /// Leaves the open page at once when nothing can be lost, and asks otherwise.
    fn leave_workspace(&mut self, exit: WorkspaceExit, cx: &mut Context<Self>) {
        let Some((_, view)) = &self.plugins.workspace else {
            return;
        };
        if view.read(cx).nothing_to_lose() {
            self.finish_workspace(exit, cx);
            return;
        }
        let Some(unsaved) = view.read(cx).unsaved(cx) else {
            self.plugins.workspace_exit = Some(exit);
            cx.notify();
            return;
        };
        let asked = view.entity_id();
        self.plugins.workspace_leaving = cx.spawn(async move |shell, cx| {
            let unsaved = unsaved.recv().await.unwrap_or(true);
            let _ = shell.update(cx, |shell: &mut Self, cx| {
                let same = shell
                    .plugins
                    .workspace
                    .as_ref()
                    .is_some_and(|(_, view)| view.entity_id() == asked);
                if !same {
                    return;
                }
                if unsaved {
                    shell.plugins.workspace_exit = Some(exit);
                    cx.notify();
                } else {
                    shell.finish_workspace(exit, cx);
                }
            });
        });
    }

    fn finish_workspace(&mut self, exit: WorkspaceExit, cx: &mut Context<Self>) {
        match exit {
            WorkspaceExit::Back => self.close_plugin_workspace(),
            WorkspaceExit::Switch(next) => self.start_plugin_workspace(next, cx),
            WorkspaceExit::Reopen => {
                if let Some((id, _)) = &self.plugins.workspace {
                    self.start_plugin_workspace(id.clone(), cx);
                }
            }
        }
        cx.notify();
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
            self.plugins.notice_spot = NoticeSpot::Page;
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
                    self.plugins.notice_spot = NoticeSpot::Page;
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

    pub(crate) fn show_connector_plugin(
        &mut self,
        id: sovra_core::skills::ConnectorId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(plugin) = id.official_plugin() {
            if plugin.installed_in(&self.plugins.state.library).is_err() {
                // A search for the official title can hide the conflicting entry.
                self.focus_plugin(PluginFilter::Yours, plugin.id(), window, cx);
            } else {
                self.focus_plugin(PluginFilter::Official, plugin.title.into(), window, cx);
            }
        } else {
            self.focus_plugin(PluginFilter::Official, id.title().into(), window, cx);
        }
    }

    fn focus_plugin(
        &mut self,
        filter: PluginFilter,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(sovra_core::NavTab::Plugins, cx);
        self.plugins.filter = filter;
        self.plugins.installed_page = 0;
        self.plugins
            .search
            .update(cx, |input, cx| input.set_value(query, window, cx));
        self.plugins.scroll.set_offset(gpui_kit::Point::default());
    }

    pub(crate) fn start_local_plugin(
        &mut self,
        plugin: &'static OfficialPlugin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_plugin(PluginFilter::Official, plugin.title.into(), window, cx);
        if self.plugins.state.busy {
            return;
        }
        let Some(connection) = plugin
            .connection
            .filter(|connection| connection.host.is_some())
        else {
            return;
        };
        let id = plugin.id();
        if plugin
            .installed_in(&self.plugins.state.library)
            .is_ok_and(|item| item.is_some_and(|item| item.enabled))
        {
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::Mcp(McpCommand::Connect {
                    name: connection.name.into(),
                    address: connection.address.into(),
                    secret: None,
                }));
        } else {
            self.plugins.start_after_install = Some(id.clone());
            self.plugin_command(PluginCommand::InstallOfficial { id }, cx);
        }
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
            | PluginCommand::AddFromFolder { .. }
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
        if matches!(
            &command,
            PluginCommand::AddFromGitHub { .. } | PluginCommand::Browse { .. }
        ) {
            self.plugins.just_added = None;
        }
        self.plugins.notice_spot = match &command {
            PluginCommand::AddFromGitHub { .. } => NoticeSpot::GitHub,
            PluginCommand::Browse { .. } => NoticeSpot::Catalog,
            PluginCommand::Install { .. }
            | PluginCommand::NextPage
            | PluginCommand::PreviousPage
            | PluginCommand::Inspect { .. }
            | PluginCommand::SetEnabled { .. }
            | PluginCommand::CheckForUpdate { .. }
            | PluginCommand::ApplyUpdate { .. }
            | PluginCommand::Remove { .. }
            | PluginCommand::InstallExample(_)
            | PluginCommand::Workspace(_)
            | PluginCommand::AllowCode { .. }
            | PluginCommand::AddFromFolder { .. }
            | PluginCommand::InstallOfficial { .. } => NoticeSpot::Page,
        };
        let adding = add_label(&command);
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
        if let Some(label) = adding {
            if matches!(event, PluginEvent::Busy) {
                self.plugins.state.notice = format!(
                    "Adding {label}… Sovra is reading its skills and checking what its code can reach. This takes a few seconds."
                );
                self.plugins.pending_add = Some(label);
            } else {
                self.plugins.toast = Some(PluginToast {
                    title: format!("Couldn't add {label}"),
                    message: self.plugins.state.notice.clone(),
                    problem: true,
                });
            }
        }
        cx.notify();
    }

    /// `/install-plugin <address or folder>`: adds a plugin of your own, from chat
    /// or Skills, and shows Your plugins so its progress is in view.
    pub(crate) fn install_plugin_shortcut(&mut self, typed: &str, cx: &mut Context<Self>) {
        self.select_tab(sovra_core::NavTab::Plugins, cx);
        self.plugins.filter = PluginFilter::Yours;
        self.plugins.managing = None;
        self.plugins.adding = true;
        if typed.trim().is_empty() {
            cx.notify();
            return;
        }
        let home = std::env::home_dir();
        match sovra_core::plugins::install_target(typed, home.as_deref()) {
            Ok(sovra_core::plugins::InstallTarget::GitHub(address)) => {
                self.plugin_command(PluginCommand::AddFromGitHub { address }, cx);
            }
            Ok(sovra_core::plugins::InstallTarget::Folder(directory)) => {
                self.plugin_command(PluginCommand::AddFromFolder { directory }, cx);
            }
            Err(error) => {
                self.plugins
                    .state
                    .apply(&PluginEvent::Error(error.0.clone()));
                self.plugins.toast = Some(PluginToast {
                    title: "Couldn't add that plugin".into(),
                    message: error.0,
                    problem: true,
                });
                cx.notify();
            }
        }
    }

    /// Opens the system's folder chooser; the chosen folder is added as a plugin.
    pub(crate) fn choose_plugin_folder(&mut self, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.plugins.notice_spot = NoticeSpot::Page;
            self.plugins.state.apply(&PluginEvent::Error(
                "Choose a plugin folder directly on this computer.".into(),
            ));
            cx.notify();
            return;
        }
        let selected = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add this plugin folder".into()),
        });
        self.plugins.folder_picker = Some(cx.spawn(async move |this, cx| {
            let result = selected.await;
            let _ = this.update(cx, |shell, cx| {
                shell.plugins.folder_picker = None;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(directory) = paths.into_iter().next() {
                            shell.plugin_command(PluginCommand::AddFromFolder { directory }, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        shell.plugins.notice_spot = NoticeSpot::Page;
                        shell.plugins.state.apply(&PluginEvent::Error(
                            "The folder chooser could not open. Please try again.".into(),
                        ));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// What typing `/plugins …` does after opening this page. An address goes into
    /// the GitHub box and is added exactly as **Add from GitHub** would: switched off,
    /// with the same checks. Other words fill the search, so `/plugins chart` finds one.
    pub(crate) fn plugins_from_skill(
        &mut self,
        arguments: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let words = arguments.trim();
        if words.is_empty() {
            return;
        }
        if sovra_core::plugins::GitHubRepository::parse_install(words).is_ok() {
            // The address box and its answer live on Your plugins.
            self.plugins.filter = PluginFilter::Yours;
            self.plugins.adding = true;
            self.plugins.github.update(cx, |input, cx| {
                input.set_value(words.to_owned(), window, cx);
            });
            self.add_from_github(cx);
        } else {
            self.plugins.search.update(cx, |input, cx| {
                input.set_value(words.to_owned(), window, cx);
            });
            self.plugins.installed_page = 0;
            cx.notify();
        }
    }

    fn add_from_github(&mut self, cx: &mut Context<Self>) {
        let address = self.plugins.github.read(cx).value().trim().to_owned();
        if address.is_empty() {
            self.plugins.notice_spot = NoticeSpot::GitHub;
            self.plugins.state.notice =
                "Paste a repository's address first, like https://github.com/owner/repository."
                    .into();
            self.plugins.state.problem = true;
            cx.notify();
            return;
        }
        self.plugin_command(PluginCommand::AddFromGitHub { address }, cx);
    }

    fn load_catalog(&mut self, cx: &mut Context<Self>) {
        let browser = &self.plugins;
        let typed = browser.url.read(cx).value();
        let url = if typed.trim().is_empty() {
            browser
                .state
                .library
                .catalog_url
                .clone()
                .unwrap_or_default()
        } else {
            typed.trim().to_owned()
        };
        self.plugin_command(PluginCommand::Browse { url }, cx);
    }
}

/// The Plugins page. Plugins bring skills *and* suggested connections, so they have
/// their own page instead of living inside Skills or Connections.
pub(crate) fn page(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    if let Some((_, view)) = &shell.plugins.workspace {
        if let Some(exit) = shell.plugins.workspace_exit.clone() {
            // Give the confirmation the pane while retaining the browser entity
            // and its draft. Its actions must fit even at 200% in a short window.
            return v_flex()
                .size_full()
                .min_w_0()
                .min_h_0()
                .items_center()
                .justify_center()
                .p(t.space.small)
                .child(v_flex()
                .w_full()
                .max_w(t.layout.dialog_width)
                .max_h_full()
                .min_h_0()
                .p(t.space.medium)
                .gap(t.space.medium)
                .rounded(t.radius.panel)
                .border_1()
                .border_color(cx.theme().border)
                .sovra_surface(Surface::Elevated, cx)
                .child(
                    v_flex()
                        .id("plugin-workspace-exit-message")
                        .test_support()
                        .role(gpui_kit::Role::Alert)
                        .aria_label("Leave without saving? This page may have changes it has not saved. Keep working to save them.")
                        .min_w_0()
                        .min_h_0()
                        .gap(t.space.small)
                        .overflow_y_scroll()
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child("Leave without saving?"),
                        )
                        .child(div().sovra_text(TextRole::Body, cx).child(
                            "This page may have changes it has not saved. Keep working to save them.",
                        )),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .flex_shrink_0()
                        .gap(t.space.small)
                        .child(
                            design::primary_button("plugin-workspace-keep", "Keep working", cx).on_click(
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
                                    WorkspaceExit::Switch(_) => "Open the other page",
                                    WorkspaceExit::Back => "Leave without saving",
                                    WorkspaceExit::Reopen => "Reopen without saving",
                                },
                                cx,
                            )
                            .on_click(cx.listener(
                                move |shell, _, _, cx| {
                                    // A listener can run more than once, so it keeps `exit`.
                                    shell.finish_workspace(exit.clone(), cx);
                                },
                            )),
                        ),
                ))
                .into_any_element();
        }
        // Large text in a short window, or a narrow pane: one row of short controls
        // leaves the page room. Full labels and a wrapped title took three rows and
        // pushed the page out of the window.
        let short = shell.short_window;
        let tight = short || shell.plugins.width_class < design::WidthClass::Expanded;
        return v_flex()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            // The library is not drawn while a workspace is open, so the workspace
            // measures the same pane itself and a resize still reaches the toolbar.
            .child(design::width_probe(cx, |shell: &mut Shell| {
                &mut shell.plugins.width_class
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .when(!short, gpui_kit::Styled::flex_wrap)
                    .flex_shrink_0()
                    .items_center()
                    .px(if tight { t.space.small } else { t.space.medium })
                    .py(t.space.small)
                    .gap(t.space.small)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        design::button(
                            "plugin-workspace-back",
                            if tight { "Back" } else { "Back to Plugins" },
                            cx,
                        )
                        .flex_shrink_0()
                        .accessibility_label("Back to Plugins")
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.leave_workspace(WorkspaceExit::Back, cx);
                        })),
                    )
                    // The smallest pane has room for a few letters of the name at most;
                    // "Tr…" said nothing, so the page's own heading names it there.
                    .child(match shell.plugins.width_class {
                        design::WidthClass::Compact => div().flex_1(),
                        design::WidthClass::Medium
                        | design::WidthClass::Expanded
                        | design::WidthClass::Large
                        | design::WidthClass::ExtraLarge => div()
                            .min_w_0()
                            .flex_1()
                            .map(|title| {
                                if tight {
                                    title.truncate()
                                } else {
                                    title.whitespace_normal()
                                }
                            })
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(view.read(cx).title().to_owned()),
                    })
                    .children(crate::plugin_workspace::WorkspaceView::copy_button(
                        view, short, cx,
                    ))
                    .child(
                        design::bar_button(
                            "plugin-workspace-reopen",
                            "Reopen",
                            IconName::RefreshCw,
                            short,
                            cx,
                        )
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.leave_workspace(WorkspaceExit::Reopen, cx);
                        })),
                    )
                    // Last, so if the row still wraps it goes beside Reopen; beside the
                    // title it squeezed the title into a tall sliver.
                    .child(sealed_box_button(
                        "plugin-workspace-sealed-box",
                        WORKSPACE_SEALED_BOX,
                        sovra_core::plugins::WORKSPACE_SAFETY_GUIDE,
                        tight,
                        cx,
                    )),
            )
            // The page gets what the toolbar leaves, never the full height again. A
            // column, so the view below fills exactly that height and what it shows
            // above its page (a problem, a notice) shrinks instead of pushing the page
            // out of the window.
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(view.clone()),
            )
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
        .role(gpui_kit::Role::ScrollView)
        .aria_label("Plugins")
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
                .child(welcome(shell, cx))
                .child(filters(shell, cx))
                .children(notice_at(NoticeSpot::Page, shell, cx))
                .children(pending_workspace(shell, cx))
                .children(catalogue(shell, cx)),
        )
        .into_any_element()
}

/// Title, one sentence about a plugin, and the search. The same band as Skills.
fn welcome(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("plugins-hero")
        .test_support()
        .aria_label("Plugins. A plugin adds ready-made skills or tools. You choose what to add, and plugins you add yourself stay off until you turn them on.")
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .p(t.space.large)
        .sovra_surface(Surface::HeroBanner, cx)
        .rounded(t.radius.panel)
        .child(design::page_header(
            "Plugins",
            "A plugin adds ready-made skills or tools. You choose what to add, and plugins you add yourself stay off until you turn them on.",
            cx,
        ))
        .child(
            div().w_full().max_w(t.layout.reading_width).child(
                Input::new(&shell.plugins.search)
                    .id("plugin-search")
                    .aria_label("Find a plugin on this page by name or words")
                    .prefix(
                        Icon::new(IconName::Search)
                            .small()
                            .text_color(t.text_secondary),
                    )
                    .cleanable(true),
            ),
        )
        .child(safety_note(shell.plugins.width_class, cx))
}

/// The sealed box in one sentence, worded as on the website, with its guide one click away.
const SAFETY_NOTE: &str = "Safe by design: plugin code runs in a sealed box. It cannot see your files, accounts or other plugins, and nothing runs until you choose Allow and turn on.";
/// The same promise for a narrow pane, where the full sentence at large text sizes would
/// be taller than the visible page. Screen readers still hear [`SAFETY_NOTE`].
const SAFETY_NOTE_SHORT: &str = "Plugin code runs in a sealed box.";

fn safety_note(width: design::WidthClass, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    // A narrow pane at large text cut the full button label short, so it says less there,
    // and stacks the button under the sentence: side by side, the short label left the
    // sentence only a sliver of the row.
    let (shown, guide, stacked) = match width {
        design::WidthClass::Compact | design::WidthClass::Medium => {
            (SAFETY_NOTE_SHORT, "How it works", true)
        }
        design::WidthClass::Expanded
        | design::WidthClass::Large
        | design::WidthClass::ExtraLarge => (SAFETY_NOTE, "How the sealed box works", false),
    };
    let t = design::tokens(cx);
    let row = div()
        .id("plugins-safety")
        .test_support()
        .aria_label(SAFETY_NOTE)
        .w_full()
        .min_w_0()
        .flex()
        .gap(t.space.small);
    let row = if stacked {
        row.flex_col().items_start()
    } else {
        row.flex_row().flex_wrap().items_center()
    };
    let sentence = h_flex()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .child(
            Icon::new(IconName::ShieldCheck)
                .small()
                .flex_shrink_0()
                .text_color(t.text_secondary),
        )
        .child(
            div()
                .id("plugins-safety-text")
                .test_support()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(shown),
        );
    let sentence = if stacked {
        sentence.w_full()
    } else {
        sentence.flex_1()
    };
    row.child(sentence).child(
        design::button("plugin-safety-guide", guide, cx)
            .tooltip("How the sealed box works")
            .small()
            .ghost()
            .icon(IconName::ExternalLink)
            .on_click(|_, _, cx| cx.open_url(PLUGIN_SAFETY_GUIDE)),
    )
}

/// What a plugin's own page can reach, in the words the Plugins page and website use.
pub(crate) const WORKSPACE_SEALED_BOX: &str = "This page runs in a sealed box. It cannot reach the internet or see your files, and it can only ask Sovra for what you allowed.";

/// The **Sealed box** button on every page that shows code someone else wrote (a plugin's
/// workspace, a screen an AI made): the same shield and words as the Plugins safety note,
/// with the promise in its tooltip and spoken label, and the matching guide one click away.
pub(crate) fn sealed_box_button(
    id: &'static str,
    promise: &'static str,
    guide: &'static str,
    // A narrow pane shows only the shield: a label there wrapped the toolbar onto a new
    // row and, at large text, left the page itself no room at all.
    compact: bool,
    cx: &gpui_kit::App,
) -> gpui_kit::component::button::Button {
    design::button(id, if compact { "" } else { "Sealed box" }, cx)
        .flex_shrink_0()
        .small()
        .ghost()
        .icon(IconName::ShieldCheck)
        .tooltip(promise)
        .accessibility_label(format!(
            "{promise} Opens the guide to how the sealed box works."
        ))
        .on_click(move |_, _, cx| cx.open_url(guide))
}

/// The two tabs: what the Sovra team makes, and what the person added themselves.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PluginFilter {
    #[default]
    Official,
    Yours,
}

impl PluginFilter {
    const GROUPS: [Self; 2] = [Self::Official, Self::Yours];

    fn id(self) -> &'static str {
        match self {
            Self::Official => "plugin-tab-official",
            Self::Yours => "plugin-tab-yours",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Official => "Made by Sovra",
            Self::Yours => "Your plugins",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Official => IconName::Puzzle,
            Self::Yours => IconName::LibraryBig,
        }
    }

    fn count(self, counts: &GroupCounts) -> usize {
        match self {
            Self::Official => counts.official + counts.samples,
            Self::Yours => counts.yours + counts.catalog.unwrap_or(0),
        }
    }
}

/// How many cards each group would show for the current search.
#[derive(Clone, Copy)]
struct GroupCounts {
    official: usize,
    samples: usize,
    yours: usize,
    /// `None` when no catalog is loaded.
    catalog: Option<usize>,
}

impl GroupCounts {
    fn of(shell: &Shell, query: &str) -> Self {
        let official = usize::from(chrome_matches(query))
            + usize::from(voice_matches(query))
            + OFFICIAL_PLUGINS
                .iter()
                .filter(|plugin| official_matches(plugin, query))
                .count();
        let samples = WorkspaceExample::ALL
            .into_iter()
            .filter(|example| {
                hits(
                    query,
                    &[example.title(), example_summary(*example), example.id()],
                )
            })
            .count();
        let yours = shell
            .plugins
            .state
            .library
            .installed
            .iter()
            .filter(|plugin| personal(plugin) && matches(&plugin.entry, query))
            .count();
        let catalog = shell.plugins.state.catalog.as_ref().map(|catalog| {
            catalog
                .plugins
                .iter()
                .filter(|entry| matches(entry, query))
                .count()
        });
        Self {
            official,
            samples,
            yours,
            catalog,
        }
    }
}

fn shown_filter(shell: &Shell) -> PluginFilter {
    shell.plugins.filter
}

/// A plugin the person added, not one made by Sovra (those stay on their own cards).
fn personal(plugin: &InstalledPlugin) -> bool {
    plugin.official().is_none()
}

/// The example offer is the empty library, not a plugin, so it is not in the counts.
fn offers_example(shell: &Shell, query: &str) -> bool {
    query.is_empty() && personal_count(shell) == 0
}

fn personal_count(shell: &Shell) -> usize {
    let installed = &shell.plugins.state.library.installed;
    installed.iter().filter(|plugin| personal(plugin)).count()
}

/// Two tabs, each naming its group and how many it holds for the current search.
fn filters(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let counts = GroupCounts::of(shell, &search_query(shell, cx));
    let selected = shown_filter(shell);
    let chips = PluginFilter::GROUPS.to_vec();
    h_flex()
        .id("plugin-filters")
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.compact)
        .children(chips.into_iter().map(|filter| {
            let count = filter.count(&counts);
            let label = filter.label();
            let chip = design::button(filter.id(), format!("{label} · {count}"), cx)
                .icon(filter.icon())
                .rounded(t.radius.pill)
                .px(t.space.small)
                .selected(selected == filter)
                .toggled(selected == filter)
                .accessibility_label(format!("{label}, {count} plugins"));
            let chip = if selected == filter {
                chip.primary()
            } else {
                chip.ghost().border_1().border_color(t.material_border)
            };
            chip.on_click(cx.listener(move |shell, _, _, cx| {
                shell.plugins.filter = filter;
                shell.plugins.installed_page = 0;
                cx.notify();
            }))
        }))
}

impl PluginBrowser {
    /// The plugin drawn above the catalogue: one waiting for workspace approval,
    /// otherwise one just added from GitHub.
    fn pinned(&self) -> Option<&String> {
        self.open_after_approval
            .as_ref()
            .or(self.just_added.as_ref())
    }
}

/// The pinned plugin ([`PluginBrowser::pinned`]), above the catalogue so it stays
/// put when a filter hides the group it would otherwise sit in.
fn pending_workspace(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let id = shell.plugins.pinned()?;
    let plugin = shell
        .plugins
        .state
        .library
        .installed
        .iter()
        .find(|plugin| &plugin.entry.id == id)?;
    Some(
        v_flex()
            .id("plugin-workspace-next-step")
            .test_support()
            .w_full()
            .min_w_0()
            .child(plugin_card(0, plugin, shell, cx))
            .into_any_element(),
    )
}

/// The open tab's lists. No matches is one explanation, not a blank page.
fn catalogue(shell: &Shell, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let query = search_query(shell, cx);
    let counts = GroupCounts::of(shell, &query);
    let mut sections = Vec::new();
    match shown_filter(shell) {
        PluginFilter::Official => {
            if counts.official + counts.samples == 0 {
                return vec![no_match(cx).into_any_element()];
            }
            if counts.official > 0 {
                sections.push(official_section(shell, cx));
            }
            if counts.samples > 0 {
                sections.push(workspace_examples(shell, cx));
            }
        }
        PluginFilter::Yours => {
            let installed = personal_count(shell);
            // Someone with nothing added yet sees the ways to add straight away.
            let adding = shell.plugins.adding || (installed == 0 && query.is_empty());
            sections.push(yours_header(shell, adding, cx).into_any_element());
            if adding {
                sections.push(add_section(shell, cx).into_any_element());
            }
            if counts.yours > 0 || offers_example(shell, &query) {
                sections.push(installed_section(shell, cx));
            } else if !query.is_empty() && counts.catalog.unwrap_or(0) == 0 && !adding {
                sections.push(no_match(cx).into_any_element());
            }
            if counts.catalog.unwrap_or(0) > 0
                && let Some(catalog) = catalog_section(shell, cx)
            {
                sections.push(catalog);
            }
        }
    }
    sections
}

/// One line under a tab saying what it holds; the tab itself is the title.
fn tab_caption(text: &'static str, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .text_color(t.text_secondary)
        .child(text)
}

/// What Your plugins holds, with the one button that opens the ways to add one.
fn yours_header(shell: &Shell, adding: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let has_plugins = personal_count(shell) > 0;
    let button = if adding && has_plugins {
        design::button("plugin-add-toggle", "Done", cx).icon(IconName::Check)
    } else {
        design::primary_button("plugin-add-toggle", "Add a plugin", cx).icon(IconName::Plus)
    };
    h_flex()
        .id("plugin-yours-header")
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.medium)
        .child(div().flex_1().min_w_0().child(tab_caption(
            "Plugins you add from GitHub, a folder on this computer or a catalog. Turn one on to use its skills.",
            cx,
        )))
        .children((!adding || has_plugins).then(|| {
            button.on_click(cx.listener(|shell, _, _, cx| {
                shell.plugins.adding = !shell.plugins.adding;
                cx.notify();
            }))
        }))
}

/// The notice, when it belongs at `spot`; see [`NoticeSpot`].
fn notice_at(
    spot: NoticeSpot,
    shell: &Shell,
    cx: &Context<Shell>,
) -> Option<impl IntoElement + use<>> {
    (shell.plugins.notice_spot == spot)
        .then(|| notice(&shell.plugins.state, cx))
        .flatten()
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

/// Samples included with Sovra, as the same equal-width cards as the other lists.
fn workspace_examples(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let query = search_query(shell, cx);
    let tone = t.tiles.categories[0];
    let examples: Vec<_> = WorkspaceExample::ALL
        .into_iter()
        .enumerate()
        .filter(|(_, example)| {
            hits(
                &query,
                &[example.title(), example_summary(*example), example.id()],
            )
        })
        .collect();
    if examples.is_empty() {
        return v_flex().into_any_element();
    }
    let count = examples.len();
    let cards = examples
        .into_iter()
        .map(|(index, example)| workspace_card(index, example, shell, cx).into_any_element())
        .collect();
    v_flex()
        .id("plugin-workspaces")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(heading(
            IconName::Sparkles,
            tone,
            "Try a sample",
            Some(count),
            "These samples are included with Sovra. They use no account, internet connection or AI model.",
            cx,
        ))
        .child(grid(cards, columns(shell.plugins.width_class), cx))
        .into_any_element()
}

fn example_summary(example: WorkspaceExample) -> &'static str {
    match example {
        WorkspaceExample::StockChart => "Look at a sample price chart. It stays on this computer.",
        WorkspaceExample::ProjectBoard => {
            "Look at a sample project board. It stays on this computer."
        }
    }
}

fn workspace_card(
    index: usize,
    example: WorkspaceExample,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let installed = shell
        .plugins
        .state
        .library
        .installed
        .iter()
        .find(|plugin| plugin.entry.id == example.id());
    let enabled = installed.is_some_and(|plugin| plugin.enabled);
    let exists = installed.is_some();
    let summary = example_summary(example);
    let status = match (exists, enabled) {
        (false, _) => "Not added",
        (true, true) => "On",
        (true, false) => "Off",
    };
    let action = if enabled { "Open" } else { "Try it" };
    let tone = t.tiles.categories[0];
    card(cx)
        .id(("plugin-workspace-card", index))
        .test_support()
        .aria_label(format!("{}, {status}. {summary}", example.title()))
        .hover(|style| style.border_color(t.material_border_strong))
        .child(card_title(
            example.title(),
            IconName::Sparkles,
            tone,
            status,
            cx,
        ))
        .child(summary_line(
            ("plugin-workspace-summary", index),
            summary,
            cx,
        ))
        .child(div().flex_1())
        .child(
            h_flex().flex_wrap().pt(t.space.compact).child(
                design::primary_button(("plugin-workspace-example", index), action, cx)
                    .small()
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
            ),
        )
}

/// A section title: an icon tile, a heading, a one-line blurb, and a count for a list.
fn heading(
    icon: IconName,
    tone: design::TileTone,
    title: &str,
    count: Option<usize>,
    blurb: &str,
    cx: &Context<Shell>,
) -> Div {
    let t = design::tokens(cx);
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
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(title.to_owned()),
                        )
                        .children(count.map(|count| pill(count.to_string(), tone, cx))),
                )
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(blurb.to_owned()),
                ),
        )
}

fn card_title(
    title: &str,
    icon: IconName,
    tone: design::TileTone,
    status: &str,
    cx: &Context<Shell>,
) -> Div {
    let t = design::tokens(cx);
    let status_tone = if status == "On" {
        t.tiles.categories[2]
    } else {
        t.tiles.neutral
    };
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .child(tile(icon, tone, cx))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .whitespace_normal()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(title.to_owned()),
        )
        .child(pill(status, status_tone, cx))
}

fn summary_line(
    id: impl Into<gpui_kit::ElementId>,
    text: impl Into<SharedString>,
    cx: &Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let text = text.into();
    div()
        .id(id.into())
        .test_support()
        .aria_label(text.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .text_color(t.text_secondary)
        .child(text)
        .into_any_element()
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
    if source_folder(&plugin.catalog_url).is_some() {
        return "On this computer".into();
    }
    match &plugin.github {
        None => format!("From a catalog · version {}", plugin.entry.version),
        Some(_) if plugin.official().is_some() => "Made by Sovra".to_owned(),
        Some(_) => "From GitHub".to_owned(),
    }
}

/// The name a plugin goes by: an official plugin's everyday name, else its own title.
fn display_title(plugin: &InstalledPlugin) -> String {
    plugin.official().map_or_else(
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
fn official_section(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let query = search_query(shell, cx);
    let mut cards: Vec<AnyElement> = Vec::new();
    // Chrome is one card, so it cannot share the catalogue grid. On a wide
    // window that grid has three columns; a leading card would leave Raspberry
    // Pi at the end of the first row and BeagleBone at the start of the next.
    let chrome = chrome_matches(&query).then(|| chrome_card(shell, cx).into_any_element());
    if voice_matches(&query) {
        cards.push(voice_card(shell, cx).into_any_element());
    }
    let shown: Vec<_> = OFFICIAL_PLUGINS
        .iter()
        .enumerate()
        .filter(|(_, plugin)| official_matches(plugin, &query))
        .collect();
    for (index, plugin) in &shown {
        let managed = shell.plugins.managing.as_deref() == Some(plugin.id().as_str());
        let installed = plugin
            .installed_in(&shell.plugins.state.library)
            .ok()
            .flatten();
        match installed.filter(|_| managed) {
            Some(installed) => cards.push(manage_card(*index, plugin, installed, shell, cx)),
            None => cards.push(official_card(*index, plugin, shell, cx).into_any_element()),
        }
    }
    if chrome.is_none() && cards.is_empty() {
        return v_flex().into_any_element();
    }
    let across = columns(shell.plugins.width_class);
    v_flex()
        .id("plugin-official")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(tab_caption(
            "Ready-made plugins from the Sovra team. One click installs everything and turns it on.",
            cx,
        ))
        .children(chrome.map(|card| grid(vec![card], across, cx).into_any_element()))
        .children((!cards.is_empty()).then(|| grid(cards, across, cx).into_any_element()))
        .into_any_element()
}

/// Ids for a managed Sovra plugin's controls, apart from the cards in Your plugins.
const MANAGED_INDEX: usize = 10_000;

/// An installed Sovra plugin's full controls, in place of its card, with a way back.
fn manage_card(
    index: usize,
    plugin: &'static OfficialPlugin,
    installed: &InstalledPlugin,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    v_flex()
        .id(("plugin-official-managing", index))
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            design::button(("plugin-official-back", index), "Back", cx)
                .small()
                .ghost()
                .icon(IconName::ArrowLeft)
                .accessibility_label(format!("Back to {}", plugin.title))
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.plugins.managing = None;
                    shell.plugins.confirm_remove = None;
                    cx.notify();
                })),
        )
        .child(plugin_card(MANAGED_INDEX + index, installed, shell, cx))
        .into_any_element()
}

/// Sovra's Chrome plugin. One click installs Chrome, the helper and the connection.
fn chrome_card(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let browser = &shell.plugins;
    let status = if browser.chrome_ready {
        "Ready"
    } else if browser.chrome_installing {
        "Installing"
    } else {
        "Install"
    };
    let action = if browser.chrome_ready {
        "Ready"
    } else if browser.chrome_installing {
        "Installing"
    } else {
        "Install Chrome"
    };
    let summary = "Sovra opens websites in a Chrome window you can watch, and reads them for you.";
    let note = browser.chrome_note.clone();
    card(cx)
        .id("plugin-chrome-card")
        .test_support()
        .aria_label(format!("Chrome. {status}. {summary}"))
        .child(card_title(
            "Chrome",
            IconName::Globe,
            t.tiles.categories[1],
            status,
            cx,
        ))
        .child(summary_line("plugin-chrome-summary", summary, cx))
        .child(summary_line("plugin-chrome-status", status, cx))
        .children(note.map(|note| summary_line("plugin-chrome-note", note, cx)))
        .child(
            design::primary_button("plugin-chrome-install", action, cx)
                .disabled(browser.chrome_installing || browser.chrome_ready)
                .accessibility_label("Install the Sovra Chrome plugin")
                .on_click(cx.listener(|shell, _, _, cx| {
                    if shell.plugins.chrome_installing || shell.plugins.chrome_ready {
                        return;
                    }
                    shell.plugins.chrome_installing = true;
                    let _ = cx.global::<RuntimeClient>().0.send(Command::Chrome(
                        sovra_core::chrome_helper::ChromeCommand::Prepare,
                    ));
                    cx.notify();
                })),
        )
}

/// Voice stays in Made by Sovra, once, in the same card chrome as the other plugins.
fn voice_card(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let status = voice_face(shell);
    let summary = "Speak instead of typing, and hear messages read aloud.";
    card(cx)
        .id("plugin-voice-card")
        .test_support()
        .aria_label(format!("Voice. {status}. {summary}"))
        .child(card_title(
            "Voice",
            IconName::Mic,
            t.tiles.categories[4],
            status,
            cx,
        ))
        .child(summary_line("plugin-voice-summary", summary, cx))
        .child(crate::voice_view::panel(shell, true, cx))
}

fn voice_face(shell: &Shell) -> &'static str {
    let state = &shell.voice.state;
    if !state.installed {
        "Not added"
    } else if state.enabled {
        "On"
    } else {
        "Off"
    }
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
    let id = plugin.id();
    let lookup = plugin.installed_in(&state.library);
    let conflict = lookup.is_err();
    let busy = state.busy || conflict;
    let installed = lookup.ok().flatten();
    let enabled = installed.is_some_and(|installed| installed.enabled);
    let installing = state.busy && browser.installing.as_deref() == Some(id.as_str());
    let title = plugin.title;

    let status = match installed {
        Some(item) if item.enabled => "On",
        Some(_) => "Off",
        None if conflict => "Check Your plugins",
        None => "Not added",
    };
    let mut does = v_flex()
        .id(("plugin-official-about", index))
        .test_support()
        .aria_label(format!(
            "What it does. {} Needs: {} Not this: {}",
            plugin.does.join(" "),
            plugin.needs,
            plugin.good_to_know
        ))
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
                cx,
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
            if service_phase == Some(McpPhase::Failed) {
                let words = shell
                    .models()
                    .read(cx)
                    .services
                    .services
                    .iter()
                    .find(|service| service.address == connection.address)
                    .map(|service| service.message.clone())
                    .unwrap_or_default();
                return Some(HostFace::Pending {
                    words,
                    action: Some(HostButton::Start(format!("Retry {}", connection.name))),
                });
            }
            let Some(report) = host_report.as_ref() else {
                return Some(HostFace::Checking {
                    words: shell
                        .models()
                        .read(cx)
                        .services
                        .services
                        .iter()
                        .find(|service| service.address == connection.address)
                        .map_or_else(
                            || format!("Checking whether {} is running.", host.name),
                            |service| service.message.clone(),
                        ),
                });
            };
            let decision = local_readiness(&host, report.host, report.service);
            if decision.ready && service_phase == Some(McpPhase::Connected) {
                return Some(HostFace::Ready);
            }
            let action = match decision.step {
                LocalStep::AskInstall { label } => Some(HostButton::Install(label)),
                LocalStep::AskStart { label } => Some(HostButton::Start(label)),
                LocalStep::StartService => {
                    Some(HostButton::Start(format!("Start {}", connection.name)))
                }
                LocalStep::StartHost | LocalStep::Ready => None,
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
        let local = connection.host.is_some();
        let label = if local && !connected && phase != Some(McpPhase::Connecting) {
            format!("Start {} on this computer", connection.name)
        } else { format!("{label} {}", connection.name) };
        let hint = if local && !connected {
            "Start the local service and connect Sovra in one step. The first download takes a few minutes. Your data stays on this computer."
        } else if connected {
            "Connected. Sovra works through this connection."
        } else {
            "First, connect it. Press the button, then Add server on the page that opens. A service on this computer connects at once; an online one asks you to sign in in your browser."
        };
        let button = if connected {
            design::with_status_icon(
                design::button(("plugin-official-connect", index), label.clone(), cx)
                .ghost(),
                icon,
                cx,
                )
                .disabled(true)
        } else {
            design::with_status_icon(
                design::primary_button(("plugin-official-connect", index), label.clone(), cx),
                icon,
                cx,
                )
                .disabled(busy)
        };
        let name = connection.name.to_owned();
        let address = connection.address.to_owned();
        let button = button
            .accessibility_label(if connected {
                format!("{}: connected", connection.name)
            } else if local {
                label
            } else {
                format!("{label}: open Connections with its address filled in")
            })
            .on_click(cx.listener(move |shell, _, window, cx| {
                if local {
                    let _ = cx.global::<RuntimeClient>().0.send(Command::Mcp(McpCommand::Connect {
                        name: name.clone(), address: address.clone(), secret: None,
                    }));
                    return;
                }
                shell.present_connections(
                    Some(sovra_core::CatalogueKind::WebAddress),
                    false,
                    window,
                    cx,
                );
                shell.models().update(cx, |models, cx| {
                    models.services_screen.mode = crate::service_connect_view::AddMode::Web;
                    models.services_screen.form_problem = None;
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
            let local_start = step == 0
                && plugin
                    .connection
                    .is_some_and(|connection| connection.host.is_some());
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
                    .accessibility_label(if local_start {
                        "Start Supabase on this computer".into()
                    } else {
                        format!("{}: start it in chat", action.label)
                    })
                    .disabled(busy || (local_start && service_phase == Some(McpPhase::Connecting)))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        if local_start {
                            shell.start_local_plugin(plugin, window, cx);
                        } else {
                            shell.stage_skill(&command, action.prompt, window, cx);
                        }
                    })),
            );
        }
    } else if !boards {
        let (label, icon) = if plugin
            .connection
            .is_some_and(|connection| connection.host.is_some())
            && !installing
        {
            ("Start on this computer", IconName::Play)
        } else {
            match (installing, installed.is_some()) {
                (true, _) => ("Installing…", IconName::LoaderCircle),
                (false, true) => ("Turn on", IconName::Play),
                (false, false) => ("Install", IconName::Download),
            }
        };
        let install_id = id.clone();
        actions = actions.child(
            design::with_status_icon(
                design::primary_button(("plugin-official-install", index), label, cx),
                icon,
                cx,
            )
            .accessibility_label(format!("{label} {title}"))
            .disabled(busy)
            .on_click(cx.listener(move |shell, _, window, cx| {
                if plugin
                    .connection
                    .is_some_and(|connection| connection.host.is_some())
                {
                    shell.start_local_plugin(plugin, window, cx);
                    return;
                }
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
                        steps = steps.child(row().child(host_action(
                            index,
                            plugin,
                            action,
                            busy || service_phase == Some(McpPhase::Connecting),
                            cx,
                        )));
                    }
                }
            }
        } else if let Some((hint, button, _)) = connect {
            steps = steps.child(caption(hint, cx)).child(row().child(button));
        }
        steps = steps.child(caption("What you can do next", cx));
    }
    let manage = installed.is_some().then(|| {
        design::button(("plugin-official-manage", index), "Manage", cx)
            .small()
            .ghost()
            .icon(IconName::Settings)
            .accessibility_label(format!(
                "Manage {title}: turn off, check for update or remove"
            ))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.plugins.managing = Some(id.clone());
                shell.plugins.confirm_remove = None;
                cx.notify();
            }))
    });
    let actions = steps.child(actions.child(learn).children(manage));

    card(cx)
        .id(("plugin-official-card", index))
        .test_support()
        .aria_label(format!("{title}. {status}. {}", plugin.summary))
        .hover(|style| style.border_color(t.material_border_strong))
        .child(card_title(
            title,
            official_icon(plugin),
            t.tiles.categories[4],
            status,
            cx,
        ))
        .child(summary_line(
            ("plugin-official-summary", index),
            plugin.summary,
            cx,
        ))
        .child(does)
        .children([plugin.needs, plugin.good_to_know].into_iter().map(|note| {
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(note)
        }))
        .child(div().flex_1())
        .child(actions)
}

fn search_query(shell: &Shell, cx: &gpui_kit::App) -> String {
    shell.plugins.search.read(cx).value().trim().to_lowercase()
}

fn hits(query: &str, parts: &[&str]) -> bool {
    query.is_empty() || parts.iter().any(|text| text.to_lowercase().contains(query))
}

fn official_matches(plugin: &OfficialPlugin, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let id = plugin.id();
    let mut parts = vec![
        plugin.title,
        plugin.summary,
        plugin.needs,
        plugin.good_to_know,
        plugin.repository,
        id.as_str(),
    ];
    parts.extend(plugin.does.iter().copied());
    hits(query, &parts)
}

/// Chrome is part of Made by Sovra. A search keeps it when the words are about the browser.
fn chrome_matches(query: &str) -> bool {
    const WORDS: [&str; 4] = ["chrome", "browser", "google", "helper"];
    query.is_empty()
        || WORDS
            .iter()
            .any(|word| query.split_whitespace().any(|part| part == *word))
}

/// Voice is part of Made by Sovra. A search keeps it when the words are about speaking.
fn voice_matches(query: &str) -> bool {
    const WORDS: [&str; 6] = ["voice", "speak", "microphone", "aloud", "whisper", "kokoro"];
    query.is_empty()
        || WORDS
            .iter()
            .any(|word| query.split_whitespace().any(|part| part == *word))
}

fn matches(entry: &PluginEntry, query: &str) -> bool {
    // An empty search box keeps everything and reads nothing.
    hits(query, &[&entry.title, &entry.description, &entry.id])
}

fn no_match(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("plugin-no-match")
        .test_support()
        // The heading is a child, so the empty state names itself for the same
        // check the page uses: a search with no hits is an explanation, not a blank.
        .aria_label("No matching plugins. Try a simpler word, or clear the search box to see every plugin on this page.")
        .w_full()
        .items_center()
        .p(t.space.section)
        .gap(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(tile(IconName::Search, t.tiles.neutral, cx))
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("No matching plugins"),
        )
        .child(
            div()
                .text_center()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(
                    "Try a simpler word, or clear the search box to see every plugin on this page.",
                ),
        )
}

fn installed_section(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let browser = &shell.plugins;
    let state = &browser.state;
    let query = search_query(shell, cx);
    // The card waiting for approval is drawn above the catalogue, so it is not
    // repeated here and the later cards keep the next index.
    let pending = browser.pinned().filter(|id| {
        state
            .library
            .installed
            .iter()
            .any(|plugin| &plugin.entry.id == *id)
    });
    let mut installed: Vec<_> = state
        .library
        .installed
        .iter()
        .filter(|plugin| {
            personal(plugin) && matches(&plugin.entry, &query) && pending != Some(&plugin.entry.id)
        })
        .collect();
    // The plugin just added comes first, with its one-click Turn on in view.
    installed.sort_by_key(|plugin| browser.just_added.as_ref() != Some(&plugin.entry.id));
    if installed.is_empty() {
        if query.is_empty() && personal_count(shell) == 0 && pending.is_none() {
            return v_flex()
                .id("plugin-installed")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.medium)
                .child(empty_state(state.busy, cx))
                .into_any_element();
        }
        return v_flex().into_any_element();
    }
    let last_page = installed.len().saturating_sub(1) / INSTALLED_PAGE_SIZE;
    let page = browser.installed_page.min(last_page);
    let cards = installed
        .iter()
        .skip(page * INSTALLED_PAGE_SIZE)
        .take(INSTALLED_PAGE_SIZE)
        .enumerate()
        .map(|(index, plugin)| {
            let index = index + usize::from(pending.is_some());
            plugin_card(index, plugin, shell, cx).into_any_element()
        })
        .collect();
    let mut section = v_flex()
        .id("plugin-installed")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(grid(cards, columns(shell.plugins.width_class), cx));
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
    section.into_any_element()
}

/// First visit: say what to do next and offer one safe plugin to try.
fn empty_state(busy: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("plugin-empty")
        .test_support()
        .w_full()
        .items_center()
        .p(t.space.section)
        .gap(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(tile(IconName::Puzzle, t.tiles.categories[0], cx))
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("No plugins yet"),
        )
        .child(
            div()
                .text_center()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child("Add the example plugin to see how one works. It adds a skill that helps you write a thank-you note, and you can remove it again."),
        )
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
    let status = if enabled { "On" } else { "Off" };
    let summary = if plugin.entry.description.trim().is_empty() {
        source(plugin)
    } else {
        plugin.entry.description.clone()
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
    if !confirming
        && shell.skills.find("say-settings").is_some_and(|skill| {
            skill.reading_choices().is_some()
                && skill.metadata.get(sovra_core::plugins::PLUGIN_METADATA_KEY) == Some(&id)
        })
    {
        actions = actions.child(
            design::button(("plugin-say-settings", index), "Reading settings", cx)
                .small()
                .disabled(busy)
                .accessibility_label("Open Say reading settings")
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.say_skill(None, window, cx);
                })),
        );
    }
    if plugin.entry.api_version == WORKSPACE_API_VERSION {
        let open_id = id.clone();
        actions = actions.child(
            design::primary_button(("plugin-workspace-open", index), "Open workspace", cx)
                .small()
                .disabled(busy || !enabled)
                .accessibility_label(format!("Open {title}"))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.open_plugin_workspace(open_id.clone(), cx);
                })),
        );
    }
    if plugin.github.is_some()
        || source_folder(&plugin.catalog_url).is_some()
        || WorkspaceExample::for_url(&plugin.entry.package_url).is_some()
    {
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
            "{title}. {status}. {}. {}",
            summary.trim_end_matches('.'),
            source(plugin)
        ))
        .hover(|style| style.border_color(t.material_border_strong))
        .child(card_title(&title, icon, tone, status, cx))
        .children((!plugin.entry.description.trim().is_empty()).then(|| {
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(source(plugin))
        }))
        .child(summary_line(("plugin-card-summary", index), summary, cx))
        .child(div().flex_1());
    if confirming {
        card = card.child(
            div()
                .id(("plugin-remove-warning", index))
                .test_support()
                .role(gpui_kit::Role::Alert)
                .aria_label("Removing deletes the plugin and its skills on this computer. Review any changes you made with it before you confirm.")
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
    card.child(actions)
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
            spoken.push_str(" Includes required plugin: ");
            spoken.push_str(&dependency.permission_summary());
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
        for (slot, dependency) in manifest.dependencies.iter().enumerate() {
            let summary = dependency.permission_summary();
            panel = panel.child(
                tool_row("Included automatically", &summary, cx)
                    .id(("plugin-required-plugin", slot))
                    .test_support()
                    .aria_label(format!("Included automatically. {summary}")),
            );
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
    for (skill_slot, skill) in package.skills.iter().enumerate() {
        let files = match skill.resources.len() {
            0 => String::new(),
            1 => " Comes with 1 file it can read.".to_owned(),
            count => format!(" Comes with {count} files it can read."),
        };
        let detail = format!("{}{files}", skill.description);
        panel = panel.child(
            h_flex()
                .id(SharedString::from(format!(
                    "plugin-included-skill-{index}-{skill_slot}"
                )))
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(format!("{}. {detail}", skill.title))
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
                                .child(detail),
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
            .child(
                access_line(code, cx)
                    .id(SharedString::from(format!(
                        "plugin-included-access-{index}"
                    )))
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(code.access_summary()),
            );
        for (tool_slot, tool) in code.tools.iter().enumerate() {
            panel = panel.child(
                tool_row(&tool.title, &tool.description, cx)
                    .id(SharedString::from(format!(
                        "plugin-included-tool-{index}-{tool_slot}"
                    )))
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(format!("{}. {}", tool.title, tool.description)),
            );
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
    for (svc_slot, service) in package.services.iter().enumerate() {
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
                        .id(SharedString::from(format!(
                            "plugin-included-service-{index}-{svc_slot}"
                        )))
                        .test_support()
                        .role(gpui_kit::Role::Note)
                        .aria_label(format!("{name}. {address}"))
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
                    design::button(("plugin-service", svc_slot), "Set up connection", cx)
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
                                models.services_screen.mode =
                                    crate::service_connect_view::AddMode::Web;
                                models.services_screen.form_problem = None;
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
            .id(SharedString::from(format!(
                "plugin-included-footer-{index}"
            )))
            .test_support()
            .role(gpui_kit::Role::Note)
            .aria_label(text)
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
    for (slot, line) in lines.into_iter().enumerate() {
        let required = line.starts_with("Its required plugins");
        let row = div()
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Caption, cx)
            .child(line.clone());
        review = review.child(if required {
            row.id("plugin-update-dependencies")
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label("Its required plugins have changed. Review the combined permissions before turning it on again.")
                .into_any_element()
        } else {
            row.id(SharedString::from(format!(
                "plugin-update-line-{id}-{slot}"
            )))
            .test_support()
            .role(gpui_kit::Role::Note)
            .aria_label(line)
            .into_any_element()
        });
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

/// The ways to add a plugin, plus where to start making one.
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
                .child("Paste a repository's address. Sovra adds its skills and suggested connections exactly as they are now. Your own private repositories work once GitHub is connected on Connections."),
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
                .on_click(cx.listener(|shell, _, _, cx| shell.add_from_github(cx))),
        )
        .children(notice_at(NoticeSpot::GitHub, shell, cx));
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
                .on_click(cx.listener(|shell, _, _, cx| shell.load_catalog(cx))),
        )
        .children(notice_at(NoticeSpot::Catalog, shell, cx))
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
    let folder = card(cx)
        .id("plugin-add-folder")
        .test_support()
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(tile(IconName::FolderOpen, t.tiles.categories[3], cx))
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("From a folder on this computer"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("Making a plugin? Choose its folder to try it before you share it. Check for update reads the folder again after you change it."),
        )
        .child(
            design::button("plugin-folder-choose", "Choose folder…", cx)
                .self_start()
                .icon(IconName::FolderOpen)
                .disabled(busy || browser.folder_picker.is_some())
                .accessibility_label("Choose a plugin folder on this computer")
                .on_click(cx.listener(|shell, _, _, cx| shell.choose_plugin_folder(cx))),
        );
    let ways = grid(
        vec![
            github.into_any_element(),
            folder.into_any_element(),
            catalog.into_any_element(),
        ],
        columns(browser.width_class),
        cx,
    );
    v_flex()
        .id("plugin-add")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("Only add plugins from people you trust. A plugin's code runs only in a sealed box, and only after you allow it."),
        )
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
    if entries.is_empty() {
        return None;
    }
    let mut section = v_flex()
        .id("plugin-catalog")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(heading(
            IconName::LibraryBig,
            t.tiles.categories[5],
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
    let tone = t.tiles.categories[0];
    let mut cards = Vec::new();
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
        let status = match installed {
            Some(plugin) if plugin.enabled => "On",
            Some(_) => "Off",
            None => "Not added",
        };
        let action = if same || !compatible {
            design::button(("plugin-install", index), label, cx)
        } else {
            design::primary_button(("plugin-install", index), label, cx)
        };
        cards.push(
            card(cx)
                .id(("plugin-catalog-entry", index))
                .test_support()
                .aria_label(format!("{}. {status}. {}", entry.title, entry.description))
                .child(card_title(&entry.title, IconName::Puzzle, tone, status, cx))
                .child(
                    div()
                        .min_w_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(format!("Version {}", entry.version)),
                )
                .child(summary_line(
                    ("plugin-catalog-summary", index),
                    entry.description.clone(),
                    cx,
                ))
                .child(div().flex_1())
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
                )
                .into_any_element(),
        );
    }
    if !cards.is_empty() {
        section = section.child(grid(cards, columns(browser.width_class), cx));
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px, size};
    use sovra_runtime::Client;

    #[gpui_kit::test]
    fn the_leave_question_fits_and_keep_working_returns_to_the_same_page(cx: &mut TestAppContext) {
        for (width, height, scale) in [
            (640., 420., 100),
            (640., 420., 200),
            (2560., 1440., 100),
            (2560., 1440., 200),
        ] {
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                let (client, _commands, _events) = Client::loopback();
                let view_client = client.clone();
                cx.update(|cx| {
                    crate::init(client, cx);
                    Theme::change(mode, None, cx);
                    design::set_interface_scale(
                        sovra_core::models::InterfaceScale::from_percent(scale),
                        cx,
                    );
                });
                let example = WorkspaceExample::ProjectBoard;
                let (entry, bytes) = example.package().unwrap();
                let package = entry.verify_package(&bytes).unwrap().workspace.unwrap();
                let mut shell = None;
                let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                    let view = cx.new(|cx| Shell::new(0, window, cx));
                    view.update(cx, |shell, cx| {
                        shell.select_tab(sovra_core::NavTab::Plugins, cx);
                        let page = cx.new(|cx| {
                            crate::plugin_workspace::WorkspaceView::new(
                                7,
                                std::sync::Arc::new(package),
                                view_client,
                                cx,
                            )
                        });
                        shell.plugins.workspace = Some((entry.id.clone(), page));
                        shell.plugins.workspace_exit = Some(WorkspaceExit::Back);
                    });
                    shell = Some(view.clone());
                    Root::new(view, window, cx)
                });
                let shell = shell.unwrap();
                let page = cx.read(|cx| {
                    let (_, page) = shell.read(cx).plugins.workspace.as_ref().unwrap();
                    page.entity_id()
                });
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    for id in ["plugin-workspace-keep", "plugin-workspace-confirm-exit"] {
                        let bounds = window.find(id).bounds();
                        assert!(
                            bounds.left() >= px(0.)
                                && bounds.right() <= px(width)
                                && bounds.top() >= px(0.)
                                && bounds.bottom() <= px(height),
                            "{id} is outside the window at {scale}% {mode:?}: {bounds:?}"
                        );
                    }
                    assert!(window.try_find("plugin-workspace-view").is_none());
                    window.click("plugin-workspace-keep", cx);
                    window.render_frame(cx);
                    assert!(window.try_find("plugin-workspace-view").is_some());
                    let (_, kept) = shell.read(cx).plugins.workspace.as_ref().unwrap();
                    assert_eq!(kept.entity_id(), page, "the draft's page is not rebuilt");
                    // Keeping a draft alive in the background must not make it the
                    // active workspace on a paired phone when the person opens Skills.
                    let inspect = |window: &mut Window, cx: &mut gpui_kit::App| {
                        let crate::development_view::Output::Data(view) =
                            crate::remote_control_view::execute(
                                sovra_core::development::UiRequest::Inspect {},
                                "workspace-test",
                                None,
                                Some(shell.clone()),
                                gpui_kit::Bounds::new(
                                    gpui_kit::Point::default(),
                                    window.viewport_size(),
                                ),
                                window,
                                cx,
                            )
                            .unwrap()
                        else {
                            panic!("expected a phone inspection")
                        };
                        view
                    };
                    assert_eq!(inspect(window, cx)["active_workspace_plugin"], entry.id);
                    shell.update(cx, |shell, cx| {
                        shell.select_tab(sovra_core::NavTab::Skills, cx);
                    });
                    window.render_frame(cx);
                    let skills = inspect(window, cx);
                    assert_eq!(skills["active_tab"], "Skills");
                    assert!(skills.get("active_workspace_plugin").is_none());
                    window.remove_window();
                })
                .unwrap();
            }
        }
    }
}
