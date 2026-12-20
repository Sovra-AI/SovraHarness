//! A native child browser for a verified plugin package. Navigation, permissions,
//! downloads and resource serving are host policy; domain actions use Client only.

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Disableable as _, v_flex};
use gpui_kit::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window,
    canvas, div,
};
use sovra_core::screens::{SCREEN_BRIDGE, ScreenCommand};
use sovra_core::{
    Command,
    plugins::{
        MAX_WORKSPACE_MESSAGE_BYTES, PluginCommand, PluginWorkspace, WorkspaceCommand,
        WorkspaceEvent, WorkspaceReply, workspace_asset_type,
    },
};
use sovra_runtime::Client;

use crate::design::{self, SovraStyled as _, Surface, TextRole};

mod development;
mod embed;

const SCHEME: &str = "sovra-workspace";
use sovra_core::plugins::{WORKSPACE_BRIDGE as BRIDGE, WORKSPACE_POLICY as POLICY};

enum NativeEvent {
    Loaded,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IpcState {
    Ready,
    Waiting,
    Closed,
}

#[derive(Debug, PartialEq, Eq)]
enum IpcAdmission {
    Forward,
    Reject,
    Ignore,
}

fn admit_ipc(gate: &Cell<IpcState>, bytes: usize) -> IpcAdmission {
    match gate.get() {
        IpcState::Closed => IpcAdmission::Ignore,
        IpcState::Ready if bytes <= MAX_WORKSPACE_MESSAGE_BYTES => {
            gate.set(IpcState::Waiting);
            IpcAdmission::Forward
        }
        IpcState::Ready | IpcState::Waiting => {
            gate.set(IpcState::Closed);
            IpcAdmission::Reject
        }
    }
}

fn finish_ipc(gate: &Cell<IpcState>) {
    if gate.get() == IpcState::Waiting {
        gate.set(IpcState::Ready);
    }
}

/// Where the browser window belongs, in the parent window's device pixels.
///
/// Logical sizes are not safe to hand to the browser: GPUI follows the display's
/// real scale (1.42 on a large monitor, say), while GTK only knows whole numbers.
/// Converting here once keeps the page exactly over its pane on every display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placement {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl Placement {
    /// `None` when no whole pixel of the pane is on screen.
    fn new(pane: Bounds<Pixels>, scale: f32) -> Option<Self> {
        // Round the edges, not the size, so neighbours never overlap or gap.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "window coordinates are far inside i32, and `as` saturates"
        )]
        let edge = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let (x, y) = (edge(pane.left()), edge(pane.top()));
        let width = u32::try_from(edge(pane.right()) - x).ok()?;
        let height = u32::try_from(edge(pane.bottom()) - y).ok()?;
        (width > 0 && height > 0).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn rect(self) -> wry::Rect {
        wry::Rect {
            position: wry::dpi::PhysicalPosition::new(self.x, self.y).into(),
            size: wry::dpi::PhysicalSize::new(self.width, self.height).into(),
        }
    }
}

/// How long a "copy saved" line stays before it gives its space back to the page.
const NOTICE_TIME: std::time::Duration = std::time::Duration::from_secs(8);

/// How long the page may take to say whether it has unsaved changes.
const ANSWER_TIME: std::time::Duration = std::time::Duration::from_millis(400);

/// Which worker answers this page. The browser and its limits are the same for both.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
    Plugin,
    Screen,
}

impl Host {
    fn request(self, session: u64, message: String) -> Command {
        match self {
            Self::Plugin => Command::Plugins(PluginCommand::Workspace(WorkspaceCommand::Request {
                session,
                message,
            })),
            Self::Screen => Command::Screens(ScreenCommand::Request { session, message }),
        }
    }

    fn close(self, session: u64) -> Command {
        match self {
            Self::Plugin => Command::Plugins(PluginCommand::Workspace(WorkspaceCommand::Close {
                session,
            })),
            Self::Screen => Command::Screens(ScreenCommand::Close { session }),
        }
    }

    fn bridge(self) -> &'static str {
        match self {
            Self::Plugin => BRIDGE,
            Self::Screen => SCREEN_BRIDGE,
        }
    }
}

struct OpenSession {
    host: Host,
    session: u64,
    client: Client,
}

impl Drop for OpenSession {
    fn drop(&mut self) {
        let _ = self.client.send(self.host.close(self.session));
    }
}

pub(crate) struct WorkspaceView {
    host: Host,
    session: u64,
    package: Arc<PluginWorkspace>,
    client: Client,
    browser: Option<embed::Page>,
    /// Tells the runtime when the page ends. With none, nothing may open it again.
    open: Option<OpenSession>,
    signal: async_channel::Sender<NativeEvent>,
    ipc: Rc<Cell<IpcState>>,
    visible: bool,
    /// What the browser was last told, so an unchanged frame costs nothing.
    shown: Option<bool>,
    placed: Option<(Placement, f32)>,
    loaded: bool,
    development_focus: bool,
    development_origin: (f32, f32),
    problem: Option<String>,
    theme: Option<serde_json::Value>,
    saved_data: Option<serde_json::Value>,
    pending_copy: Option<String>,
    copy_number: u32,
    copy_notice: String,
    copy_notice_timer: Task<()>,
    _native: Task<()>,
    _deadline: Task<()>,
    #[cfg(target_os = "linux")]
    _gtk: Task<()>,
}

impl WorkspaceView {
    pub(crate) fn title(&self) -> &str {
        &self.package.manifest.title
    }

    pub(crate) fn new(
        session: u64,
        package: Arc<PluginWorkspace>,
        client: Client,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::hosted(Host::Plugin, session, package, client, cx)
    }

    /// A screen an AI made, answered by the screens worker.
    pub(crate) fn screen(
        session: u64,
        package: Arc<PluginWorkspace>,
        client: Client,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::hosted(Host::Screen, session, package, client, cx)
    }

    pub(crate) fn screen_reply(&mut self, reply: &WorkspaceReply, cx: &mut Context<Self>) {
        self.reply(reply);
        cx.notify();
    }

    /// Tells a screen that a change the person agreed to went through.
    pub(crate) fn changed(&self) {
        if let Some(browser) = &self.browser
            && let Err(error) = browser.evaluate_script("window.__sovraChanged()")
        {
            tracing::warn!(%error, "screen could not refresh after a change");
        }
    }

    /// Lets the person point at a part of a screen, or stops it.
    pub(crate) fn pick(&self, on: bool) {
        if let Some(browser) = &self.browser
            && let Err(error) = browser.evaluate_script(&format!("window.__sovraPick({on})"))
        {
            tracing::warn!(%error, "screen could not start pointing");
        }
    }

    fn hosted(
        host: Host,
        session: u64,
        package: Arc<PluginWorkspace>,
        client: Client,
        cx: &mut Context<Self>,
    ) -> Self {
        let (signal, receiver) = async_channel::bounded(8);
        let native = cx.spawn(async move |view, cx| {
            while let Ok(event) = receiver.recv().await {
                if view
                    .update(cx, |view: &mut Self, cx| {
                        match event {
                            NativeEvent::Loaded => {
                                view.loaded = true;
                                view.theme = None;
                                // GTK settles its own layout while the page loads.
                                view.placed = None;
                            }
                            NativeEvent::Failed(message) => view.fail(message),
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let deadline = cx.spawn(async move |view, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
            let _ = view.update(cx, |view: &mut Self, cx| {
                if !view.loaded && view.problem.is_none() {
                    view.fail("This workspace did not finish opening. Choose Reopen to try again; your saved data is kept.".into());
                    cx.notify();
                }
            });
        });
        #[cfg(target_os = "linux")]
        let gtk = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                if view
                    .update(cx, |view: &mut Self, _| {
                        if view.browser.is_some() {
                            // Bound each pump so an untrusted page cannot monopolize
                            // GPUI's event loop by scheduling more GTK callbacks.
                            for _ in 0..8 {
                                if !gtk::events_pending() {
                                    break;
                                }
                                gtk::main_iteration_do(false);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            host,
            session,
            package,
            open: Some(OpenSession {
                host,
                session,
                client: client.clone(),
            }),
            client,
            browser: None,
            signal,
            ipc: Rc::new(Cell::new(IpcState::Ready)),
            visible: true,
            shown: None,
            placed: None,
            loaded: false,
            development_focus: false,
            development_origin: (0., 0.),
            problem: None,
            theme: None,
            saved_data: None,
            pending_copy: None,
            copy_number: 0,
            copy_notice: String::new(),
            copy_notice_timer: Task::ready(()),
            _native: native,
            _deadline: deadline,
            #[cfg(target_os = "linux")]
            _gtk: gtk,
        }
    }

    /// Ends the page now. Letting go of this view is not enough when its window is
    /// about to close: GPUI drops a view later than it destroys the window.
    pub(crate) fn close_page(&mut self) {
        self.browser = None;
        self.open = None;
    }

    pub(crate) fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        self.sync_visibility();
    }

    /// A pane with no room for the page hides it rather than letting it spill out.
    fn sync_visibility(&mut self) {
        let show = self.visible && self.placed.is_some();
        if let Some(browser) = &self.browser
            && self.shown != Some(show)
        {
            self.shown = Some(show);
            if let Err(error) = browser.show(show) {
                tracing::warn!(%error, "workspace visibility could not change");
            }
        }
    }

    /// True when leaving cannot lose anything: the page stopped, or never finished
    /// opening, so nobody has worked in it.
    pub(crate) fn nothing_to_lose(&self) -> bool {
        self.problem.is_some() || !self.loaded
    }

    /// Asks the page whether it holds changes it has not saved. `None` when there
    /// is no page to ask yet. A page that does not answer in time counts as unsaved.
    pub(crate) fn unsaved(&self, cx: &gpui_kit::App) -> Option<async_channel::Receiver<bool>> {
        let browser = self.browser.as_ref().filter(|_| self.loaded)?;
        let (sent, received) = async_channel::bounded(1);
        // A busy or broken page must not trap the person in it.
        let late = sent.clone();
        let timer = cx.background_executor().timer(ANSWER_TIME);
        cx.background_executor()
            .spawn(async move {
                timer.await;
                let _ = late.try_send(true);
            })
            .detach();
        browser
            .evaluate_script_with_callback("window.__sovraUnsaved()", move |answer| {
                // Anything but a clear "no" keeps the question.
                let _ = sent.try_send(answer.trim() != "false");
            })
            .ok()?;
        Some(received)
    }

    /// The toolbar's copy button; absent until the page has saved something.
    pub(crate) fn copy_button(
        view: &Entity<Self>,
        short: bool,
        cx: &gpui_kit::App,
    ) -> Option<impl IntoElement> {
        let this = view.read(cx);
        let saved = this.saved_data.as_ref()?;
        if saved.as_object().is_none_or(serde_json::Map::is_empty) {
            return None;
        }
        let target = view.clone();
        Some(
            design::bar_button(
                "plugin-workspace-save-copy",
                "Save a copy",
                IconName::Copy,
                short,
                cx,
            )
            .disabled(this.pending_copy.is_some())
            .accessibility_label("Save the last saved workspace data to your saved work")
            .on_click(move |_, _, cx| target.update(cx, Self::save_copy)),
        )
    }

    /// Shows a line about the copy, then gives its space back to the page.
    fn notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.copy_notice = text;
        self.copy_notice_timer = if self.pending_copy.is_some() {
            Task::ready(())
        } else {
            cx.spawn(async move |view, cx| {
                cx.background_executor().timer(NOTICE_TIME).await;
                let _ = view.update(cx, |view: &mut Self, cx| {
                    view.copy_notice.clear();
                    cx.notify();
                });
            })
        };
        cx.notify();
    }

    pub(crate) fn apply(&mut self, event: &WorkspaceEvent, cx: &mut Context<Self>) {
        match event {
            WorkspaceEvent::Replied { session, reply } if *session == self.session => {
                self.reply(reply);
            }
            WorkspaceEvent::Closed { session, reason } if *session == self.session => {
                self.ipc.set(IpcState::Closed);
                self.browser = None;
                self.problem.get_or_insert_with(|| reason.clone());
            }
            WorkspaceEvent::Opened { .. }
            | WorkspaceEvent::Replied { .. }
            | WorkspaceEvent::Closed { .. }
            | WorkspaceEvent::Error { .. } => {}
        }
        cx.notify();
    }

    fn fail(&mut self, message: String) {
        self.ipc.set(IpcState::Closed);
        self.browser = None;
        self.problem = Some(match self.host {
            Host::Plugin => message,
            Host::Screen => message.replace("workspace", "screen"),
        });
        let _ = self.client.send(self.host.close(self.session));
    }

    fn reply(&mut self, reply: &WorkspaceReply) {
        finish_ipc(&self.ipc);
        if self.host == Host::Plugin
            && let sovra_core::plugins::WorkspaceOutcome::Ok { value } = &reply.outcome
            && value
                .get("revision")
                .and_then(serde_json::Value::as_u64)
                .is_some()
            && let Some(data) = value.get("value")
        {
            self.saved_data = Some(data.clone());
        }
        if let Some(browser) = &self.browser {
            match serde_json::to_string(reply) {
                Ok(json) => {
                    if let Err(error) =
                        browser.evaluate_script(&format!("window.__sovraReceive({json})"))
                    {
                        tracing::warn!(%error, "workspace reply could not be delivered");
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "workspace reply could not be encoded");
                }
            }
        }
    }

    fn save_copy(&mut self, cx: &mut Context<Self>) {
        let Some(data) = &self.saved_data else { return };
        if self.pending_copy.is_some() {
            return;
        }
        let Ok(content) = serde_json::to_string_pretty(data) else {
            return;
        };
        self.copy_number = self.copy_number.saturating_add(1);
        let marker = format!("workspace-{}-copy-{}", self.session, self.copy_number);
        let draft = sovra_core::artifacts::ArtifactDraft {
            title: format!("{} — saved data", self.package.manifest.title),
            kind: sovra_core::artifacts::ArtifactKind::Data,
            language: "json".into(),
            content,
            source: sovra_core::artifacts::ArtifactSource {
                message_id: marker.clone(),
                author: self.package.manifest.title.clone(),
                ..Default::default()
            },
        };
        if self
            .client
            .send(Command::Artifacts(
                sovra_core::artifacts::ArtifactCommand::Save(draft),
            ))
            .is_ok()
        {
            self.pending_copy = Some(marker);
            self.notice("Saving a copy…".into(), cx);
        } else {
            self.notice(
                "The copy could not be saved. Your workspace data is kept; try again shortly."
                    .into(),
                cx,
            );
        }
    }

    pub(crate) fn artifact_event(
        &mut self,
        event: &sovra_core::artifacts::ArtifactEvent,
        cx: &mut Context<Self>,
    ) {
        use sovra_core::artifacts::ArtifactEvent;
        match event {
            ArtifactEvent::Saved(artifact)
                if self.pending_copy.as_ref() == Some(&artifact.source.message_id) =>
            {
                self.pending_copy = None;
                self.notice("Copy saved. Find it in your saved work.".into(), cx);
            }
            ArtifactEvent::Error(message) if self.pending_copy.is_some() => {
                self.pending_copy = None;
                self.notice(
                    format!("The copy was not confirmed: {message}. Your workspace data is kept."),
                    cx,
                );
            }
            ArtifactEvent::Loaded(_)
            | ArtifactEvent::Saved(_)
            | ArtifactEvent::Error(_)
            | ArtifactEvent::BuildStatus { .. }
            | ArtifactEvent::Deployed { .. }
            | ArtifactEvent::DeploymentStopped { .. }
            | ArtifactEvent::Deleted { .. }
            | ArtifactEvent::Exported { .. } => {}
        }
    }

    fn place(&mut self, pane: Bounds<Pixels>, window: &mut Window, cx: &gpui_kit::App) {
        // Native child windows ignore GPUI's clipping, so clip to the pane here.
        let pane = pane.intersect(&window.content_mask().bounds);
        self.development_origin = (f32::from(pane.origin.x), f32::from(pane.origin.y));
        let scale = window.scale_factor();
        let Some(placement) = Placement::new(pane, scale) else {
            self.placed = None;
            self.sync_visibility();
            return;
        };
        if self.browser.is_none() && self.problem.is_none() && self.open.is_some() {
            match self.build(placement, window, cx) {
                Ok(browser) => {
                    self.browser = Some(browser);
                    self.shown = None;
                    self.placed = None;
                }
                Err(message) => {
                    let _ = self.signal.try_send(NativeEvent::Failed(message));
                }
            }
        }
        if self.placed == Some((placement, scale)) {
            return;
        }
        self.placed = Some((placement, scale));
        // Showing first matters: GTK drops a size given to a hidden widget.
        self.sync_visibility();
        if let Some(browser) = &self.browser
            && let Err(error) = browser.place(placement, scale)
        {
            tracing::warn!(%error, "workspace bounds could not change");
        }
    }

    fn build(
        &self,
        placement: Placement,
        window: &Window,
        cx: &gpui_kit::App,
    ) -> Result<embed::Page, String> {
        match self.host {
            Host::Plugin => self.package.validate().map_err(|error| error.to_string())?,
            Host::Screen => sovra_core::screens::check_page(&self.package)?,
        }
        #[cfg(target_os = "linux")]
        gtk::init().map_err(|_| "The system webview could not start. Install WebKitGTK 4.1 and use an X11 session to open plugin workspaces.".to_owned())?;
        let origin = origin(self.session, cfg!(target_os = "windows"));
        let entry_url = format!("{origin}/{}", self.package.manifest.entry);
        let navigation_url = entry_url.clone();
        let navigated = Cell::new(false);
        let package = Arc::clone(&self.package);
        let policy = match self.host {
            Host::Plugin => POLICY,
            Host::Screen => sovra_core::screens::SCREEN_POLICY,
        };
        let client = self.client.clone();
        let (host, session) = (self.host, self.session);
        let loaded = self.signal.clone();
        let failed = self.signal.clone();
        let ipc = Rc::clone(&self.ipc);
        let builder = wry::WebViewBuilder::new()
            .with_incognito(true)
            .with_devtools(false)
            .with_clipboard(false)
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_navigation_handler(move |url| {
                allow_initial_navigation(&navigation_url, &url, &navigated)
            })
            .with_initialization_script_for_main_only(host.bridge(), false)
            .with_ipc_handler(move |request| {
                // Publisher scripts can call Wry's raw IPC directly. Bound that
                // ingress before the shared Client queue, independently of JS.
                match admit_ipc(&ipc, request.body().len()) {
                    IpcAdmission::Forward => {
                        if client.send(host.request(session, request.into_body())).is_err() {
                            ipc.set(IpcState::Closed);
                            let _ = failed.try_send(NativeEvent::Failed("Sovra could not receive this workspace action. Reopen to try again; saved data is kept.".into()));
                        }
                    }
                    IpcAdmission::Reject => {
                        let _ = client.send(host.close(session));
                        let _ = failed.try_send(NativeEvent::Failed("The workspace sent too much data or too many actions at once. Reopen it to try again; saved data is kept.".into()));
                    }
                    IpcAdmission::Ignore => {}
                }
            })
            .with_custom_protocol(SCHEME.into(), move |_, request| {
                resource(
                    &package,
                    policy,
                    session,
                    request.method().as_str(),
                    &request.uri().to_string(),
                )
            })
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    let _ = loaded.try_send(NativeEvent::Loaded);
                }
            })
            // The pane's own colour, so opening never flashes white.
            .with_background_color(design::browser_background(cx))
            .with_visible(self.visible)
            .with_url(&entry_url);
        #[cfg(debug_assertions)]
        let builder = builder.with_initialization_script(development::SCRIPT);
        #[cfg(target_os = "macos")]
        let builder = {
            use wry::WebViewBuilderExtDarwin as _;
            let failed = self.signal.clone();
            builder.with_allow_link_preview(false).with_on_web_content_process_terminate_handler(move || {
                let _ = failed.try_send(NativeEvent::Failed("The workspace stopped unexpectedly. Choose Reopen; your saved data is kept.".into()));
            })
        };
        embed::Page::open(builder, window, placement).map_err(|error| {
            tracing::warn!(%error, "plugin workspace webview could not open");
            "This computer's webview could not open the workspace. On Windows, install Microsoft Edge WebView2 Runtime; on Linux, use WebKitGTK 4.1 under X11. Your saved data is kept.".into()
        })
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let theme = design::browser_theme(window, cx);
        if self.loaded && self.theme.as_ref() != Some(&theme) {
            if let Some(browser) = &self.browser {
                let _ = browser.set_background_color(design::browser_background(cx));
                let _ = browser.evaluate_script(&format!("window.__sovraTheme({theme})"));
                #[cfg(target_os = "linux")]
                browser.style_lists(window, cx);
            }
            self.theme = Some(theme);
        }
        let view = cx.weak_entity();
        v_flex()
            .id("plugin-workspace-view")
            .test_support()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .sovra_surface(Surface::Canvas, cx)
            .children((!self.copy_notice.is_empty()).then(|| {
                div()
                    .id("plugin-workspace-notice")
                    .test_support()
                    // With no room under a wrapped toolbar, a line shrinks instead of
                    // pushing the page out of the window.
                    .min_h_0()
                    .overflow_hidden()
                    .px(t.space.medium)
                    .py(t.space.small)
                    .sovra_text(TextRole::Caption, cx)
                    .child(self.copy_notice.clone())
            }))
            .children(self.problem.as_ref().map(|message| {
                div()
                    .id("plugin-workspace-problem")
                    .test_support()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(t.space.medium)
                    .sovra_text(TextRole::Body, cx)
                    .child(message.clone())
            }))
            .children((!self.loaded && self.problem.is_none()).then(|| {
                div()
                    .min_h_0()
                    .overflow_hidden()
                    .px(t.space.medium)
                    .py(t.space.small)
                    .sovra_text(TextRole::Caption, cx)
                    .child("Opening…")
            }))
            .child(
                div()
                    .id("plugin-workspace-page")
                    .test_support()
                    .relative()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                let _ = view.update(cx, |view, cx| view.place(bounds, window, cx));
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    ),
            )
    }
}

fn origin(session: u64, windows: bool) -> String {
    if windows {
        format!("http://{SCHEME}.s{session}")
    } else {
        format!("{SCHEME}://s{session}")
    }
}

fn allow_initial_navigation(entry: &str, url: &str, navigated: &Cell<bool>) -> bool {
    // A second document would reset the bridge request IDs while keeping the
    // host's session. Only the native Reopen control may create a fresh document.
    url == entry && !navigated.replace(true)
}

fn resource(
    package: &PluginWorkspace,
    policy: &'static str,
    session: u64,
    method: &str,
    uri: &str,
) -> wry::http::Response<Cow<'static, [u8]>> {
    // WebView2's callback restores the custom scheme; the document itself uses
    // an http origin. Use the canonical callback URI on every platform.
    let origin = origin(session, false);
    let path = uri
        .strip_prefix(origin.as_str())
        .and_then(|rest| rest.strip_prefix('/'));
    let asset = path
        .filter(|_| method == "GET")
        .and_then(|path| workspace_asset_type(path).zip(package.assets.get(path)));
    let (status, mime, bytes) = asset.map_or((404, "text/plain", Vec::new()), |(mime, text)| {
        (200, mime, text.as_bytes().to_vec())
    });
    wry::http::Response::builder().status(status)
        .header("Content-Type", mime).header("Content-Security-Policy", policy)
        .header("X-Content-Type-Options", "nosniff").header("X-DNS-Prefetch-Control", "off")
        .header("Referrer-Policy", "no-referrer")
        .header("Access-Control-Allow-Origin", "*")
        .header("Permissions-Policy", "camera=(), microphone=(), geolocation=(), display-capture=(), usb=(), serial=(), bluetooth=(), payment=(), clipboard-read=(), clipboard-write=()")
        .body(Cow::Owned(bytes)).expect("fixed valid response headers and status")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_browser_ipc_cannot_queue_concurrent_or_oversized_requests() {
        let gate = Cell::new(IpcState::Ready);
        assert_eq!(
            admit_ipc(&gate, MAX_WORKSPACE_MESSAGE_BYTES),
            IpcAdmission::Forward
        );
        assert_eq!(admit_ipc(&gate, 1), IpcAdmission::Reject);
        assert_eq!(admit_ipc(&gate, 1), IpcAdmission::Ignore);
        finish_ipc(&gate);
        assert_eq!(admit_ipc(&gate, 1), IpcAdmission::Ignore);

        let gate = Cell::new(IpcState::Ready);
        assert_eq!(
            admit_ipc(&gate, MAX_WORKSPACE_MESSAGE_BYTES + 1),
            IpcAdmission::Reject
        );
        assert_eq!(admit_ipc(&gate, 1), IpcAdmission::Ignore);

        let gate = Cell::new(IpcState::Ready);
        assert_eq!(admit_ipc(&gate, 1), IpcAdmission::Forward);
        finish_ipc(&gate);
        assert_eq!(admit_ipc(&gate, 1), IpcAdmission::Forward);
    }

    /// GPUI's logical pane on a 1.4167 display once landed the page 1.4167 times
    /// too small and over the sidebar, because GTK only knows whole scales.
    #[test]
    fn the_page_covers_exactly_its_pane_at_every_display_scale() {
        use gpui_kit::{point, px, size};
        let pane = Bounds::new(point(px(256.), px(167.)), size(px(1085.), px(1286.)));
        assert_eq!(
            Placement::new(pane, 17. / 12.),
            Some(Placement {
                x: 363,
                y: 237,
                width: 1537,
                height: 1821,
            })
        );
        for scale in [1., 1.25, 17. / 12., 1.5, 2., 3.] {
            let placed = Placement::new(pane, scale).unwrap();
            let below = Bounds::new(
                point(pane.left(), pane.bottom()),
                size(pane.size.width, px(40.)),
            );
            // The next pane starts on the very pixel where this one ends.
            assert_eq!(
                Placement::new(below, scale).unwrap().y,
                placed.y + i32::try_from(placed.height).unwrap(),
                "{scale}"
            );
        }
        let nothing = Bounds::new(pane.origin, size(px(0.), px(200.)));
        assert_eq!(Placement::new(nothing, 1.5), None);
    }

    #[test]
    fn navigation_cannot_replace_the_document_and_reuse_its_session() {
        let entry = "sovra-workspace://s17/workspace/index.html";
        let navigated = Cell::new(false);
        assert!(!allow_initial_navigation(
            entry,
            "https://example.com",
            &navigated
        ));
        assert!(allow_initial_navigation(entry, entry, &navigated));
        assert!(!allow_initial_navigation(entry, entry, &navigated));
        assert!(!allow_initial_navigation(entry, "about:blank", &navigated));
    }

    #[test]
    fn resource_server_serves_only_the_bound_packages_exact_asset_paths() {
        let example = sovra_core::plugins::WorkspaceExample::ProjectBoard;
        let (entry, bytes) = example.package().unwrap();
        let package = entry.verify_package(&bytes).unwrap().workspace.unwrap();
        for windows in [false, true] {
            // Wry reverses its Windows http mapping before invoking the handler.
            let origin = origin(17, false);
            let path = format!("{origin}/workspace/index.html");
            let reply = resource(&package, POLICY, 17, "GET", &path);
            assert_eq!(reply.status(), 200);
            assert_eq!(
                reply.body().as_ref(),
                package.assets["workspace/index.html"].as_bytes()
            );
            assert_eq!(reply.headers()["Content-Type"], "text/html; charset=utf-8");
            assert_eq!(reply.headers()["X-Content-Type-Options"], "nosniff");
            assert!(
                reply.headers()["Content-Security-Policy"]
                    .to_str()
                    .unwrap()
                    .contains("connect-src 'none'")
            );
            assert_eq!(resource(&package, POLICY, 17, "POST", &path).status(), 404);
            if windows {
                assert_eq!(
                    resource(
                        &package,
                        POLICY,
                        17,
                        "GET",
                        "http://sovra-workspace.s17/workspace/index.html"
                    )
                    .status(),
                    404
                );
            }
            for uri in [
                format!("{origin}/workspace/../workspace/index.html"),
                format!("{origin}/workspace/%69ndex.html"),
                format!("{origin}/workspace/index.html?secret=yes"),
                format!("{origin}.attacker/workspace/index.html"),
                "file:///etc/passwd".into(),
                "https://example.com/workspace/index.html".into(),
            ] {
                assert_eq!(
                    resource(&package, POLICY, 17, "GET", &uri).status(),
                    404,
                    "{uri}"
                );
            }
        }
    }
}
