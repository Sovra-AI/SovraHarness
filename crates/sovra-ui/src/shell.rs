//! The main window's root view: title bar (when the app draws one), Login, the workspace, and status bar.

mod project_chat;
mod project_reader;
mod studio;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, TitleBar, WindowExt as _,
    button::ButtonVariants as _,
    h_flex,
    input::{InputEvent, InputState, TextareaState},
    v_flex,
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div, img,
};
use sovra_core::bug_reports::BugReportBanner;
use sovra_core::chat_group::ChatFor;
use sovra_core::models::ChromeKey;
use sovra_core::{
    ChatHistoryFilter, Command, NavTab, Pressed, RuntimeStatus, ScheduleCommand, ScheduleStatus,
    ScreenRoute, TaskChat, TimelineRange, WorkspaceState,
};

use crate::RuntimeClient;
use crate::chat_view::ChatPresentation;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::knowledge_view::render_knowledge_view;
use crate::login::{LoginInputs, render_login_screen};
use crate::remote_control_view::PhoneHears;
use crate::schedules_view::render_schedules_view;
use crate::sidebar::{SidebarChrome, render_sidebar};
use crate::unlock::{UnlockUi, render_recovery_key_modal, render_unlock_screen};

/// How long the UI waits to coalesce streamed tokens into one update.
const FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(8);

/// How long a first "delete" click waits for the second one.
const DELETE_CONFIRM_WINDOW: std::time::Duration = std::time::Duration::from_secs(5);

/// The delete button that was clicked once and is waiting for its second click.
/// A window-wide note (not view state) so the rows that draw the buttons, which
/// only receive the workspace state, can show "click again".
#[derive(Default)]
pub(crate) struct PendingDelete(Option<String>);

impl gpui_kit::Global for PendingDelete {}

impl PendingDelete {
    pub(crate) const RECORDING: &str = "discard-recording";

    pub(crate) fn thread(session_id: &str) -> String {
        format!("thread:{session_id}")
    }

    pub(crate) fn schedule(schedule_id: &str) -> String {
        format!("schedule:{schedule_id}")
    }

    pub(crate) fn project(id: &str) -> String {
        format!("project:{id}")
    }

    pub(crate) fn project_thing(id: &str, path: &std::path::Path) -> String {
        format!("project-thing:{id}:{}", path.display())
    }

    pub(crate) fn is(cx: &App, key: &str) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|pending| pending.0.as_deref() == Some(key))
    }
}

/// What an event changes in the window. Later ones include the earlier ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Redraw {
    /// Nothing the shell draws: another page shows it, or the open page redraws
    /// itself.
    Nothing,
    /// Words of a reply still being written change the conversation, and nothing in
    /// the sidebar or the rest of the window.
    Conversation,
    Everything,
}

/// What `event` changes while the page `open` is in front. Only what arrives many
/// times a second while something works is told apart; when in doubt, everything.
fn redraw(event: &sovra_core::Event, open: NavTab, code: &sovra_core::code::CodeState) -> Redraw {
    use sovra_core::development::DevelopmentEvent;
    use sovra_core::remote_control::RemoteEvent;
    use sovra_core::{Event, code::CodeEvent, file_index::IndexEvent};
    match event {
        Event::AgentChunk { .. }
        | Event::AgentThinkingChunk { .. }
        | Event::AgUi {
            event: sovra_core::AgUiEvent::TextMessageContent { .. },
            ..
        } => Redraw::Conversation,
        // `CodeView::observed` and `TrainingView::apply` redraw their own page.
        Event::Code(CodeEvent::Delta { .. } | CodeEvent::Preparing { .. }) | Event::Training(_) => {
            Redraw::Nothing
        }
        // The same for a terminal that is on show; no other part has its output.
        Event::Code(event) if code.only_newer_output(event) => Redraw::Nothing,
        // The answer draws the window by itself, so it is given as it is then.
        Event::Development(DevelopmentEvent::UiRequest { .. }) => Redraw::Nothing,
        Event::RemoteControl(event) if matches!(**event, RemoteEvent::UiRequest { .. }) => {
            Redraw::Nothing
        }
        // The pages that show folders and how far each one is.
        Event::FileIndex(IndexEvent::Progress(_))
            if !matches!(
                open,
                NavTab::Knowledge | NavTab::Projects | NavTab::Artifacts
            ) =>
        {
            Redraw::Nothing
        }
        _ => Redraw::Everything,
    }
}

/// Whether a sign-in address handed over by a connected service may be opened in
/// the browser: a secure page, or a plain one on this computer only.
fn sign_in_url_is_safe(url: &str) -> bool {
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // `user@host` could dress another site up as a local one.
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = authority
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .map_or_else(
            || {
                authority
                    .rsplit_once(':')
                    .map_or(authority, |(host, _)| host)
            },
            |(host, _)| host,
        );
    match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1",
        _ => false,
    }
}

/// The pages behind the Artifacts tab: saved work, decisions and the other company records.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SavedPage {
    Work,
    Decisions,
    Records,
}

/// A page in its own web view, which cannot outlive the window it is in.
enum WebPage {
    Plugin(String),
    Screen(String),
}

/// A recent Pi reference either has a matching card or is only a text mention.
/// The latter must not fall back to a different paired Pi.
pub(crate) struct ChatPiReference {
    service_id: Option<String>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent view flags; a state enum would be artificial"
)]
pub struct Shell {
    pub(crate) state: WorkspaceState,
    pub(crate) chat: ChatPresentation,
    pub(crate) preparation: crate::project_prep::PreparationView,
    focus_handle: FocusHandle,
    pub(crate) keyboard: crate::keyboard::KeyboardPlace,
    history_compact: bool,
    history_overlay_open: bool,
    /// The pane beside the chat: which one shows, docked or over the chat.
    pub(crate) side: crate::side_pane::SideSlot,
    /// Keeps the sidebar entry that holds the keyboard in view: one for the
    /// docked sidebar, one for the drawer that opens over the rail.
    nav_keys: crate::sidebar::NavKeyboard,
    drawer_keys: crate::sidebar::NavKeyboard,
    /// The window is short for its text size: the composer leaves out its tips.
    pub(crate) short_window: bool,
    /// The most lines the message box shows now.
    pub(crate) box_lines: usize,
    /// What Sovra says in the empty chat.
    pub(crate) hello: crate::welcome::Hello,
    _hello_wait: Task<()>,
    /// The window's (width, height) in rems, for pop-up panels that must fit inside it.
    pub(crate) window_rems: (f32, f32),
    pub(crate) composer_input: Entity<TextareaState>,
    /// The area around the message box, for when the box itself is no safe place for
    /// the keyboard. It is no tab stop, and Tab goes on from it to the box.
    pub(crate) composer_area: FocusHandle,
    /// That area has the keyboard.
    pub(crate) before_message_box: bool,
    /// What was typed but not sent in conversations other than the open one, so
    /// starting or opening another chat never throws words away.
    text_drafts: std::collections::HashMap<String, String>,
    /// The empty chat that was open when a task got a chat of its own. No list shows an
    /// empty chat, so New chat is the way back to what was typed there.
    left_for_a_task: Option<String>,
    /// Text to put into the message box on the next frame (a restored draft).
    pub(crate) pending_composer_text: Option<String>,
    /// What a press on a phone put into each chat's message box. Nobody typed it.
    pub(crate) phone_words: crate::phone_words::PhoneWords,
    /// What Sovra put into each chat's message box that somebody else or the AI wrote.
    pub(crate) not_typed: std::collections::HashMap<String, Vec<String>>,
    /// What the message waits for that was sent last, when it waits.
    message_waits: Option<sovra_core::MessageWaits>,
    /// What was said of the last request that was taken ([`Self::say_taken`]).
    taken: Option<String>,
    /// The chat whose unsent message stays in the box while a button's action runs.
    pub(crate) draft_stays: Option<String>,
    /// Lets a first "delete" click expire if it is not followed by a second.
    delete_confirm_timer: Option<Task<()>>,
    _rename_events: Subscription,
    /// Once a draft has been started, don't restart its introductory animation.
    pub(crate) started_chat_drafts: std::collections::HashSet<String>,
    /// The message box held text when it last changed.
    writing: bool,
    pub(crate) skills: sovra_core::skills::SkillCatalog,
    pub(crate) skill_menu: crate::skill_menu::MenuState,
    pub(crate) phone_install: crate::phone_install_view::PhoneInstallUi,
    /// A coding helper being set up, and when that was asked: its set-up skill
    /// starts in chat as soon as its plugin is here.
    pub(crate) pending_helper_setup: Option<(&'static str, std::time::Instant)>,
    pub(crate) skill_library: crate::skill_library::SkillLibrary,
    pub(crate) plugins: crate::plugin_browser::PluginBrowser,
    pub(crate) screen: crate::screen_pane::ScreenPane,
    pub(crate) workflows: crate::workflows_view::WorkflowsPage,
    /// The workflow open beside the chat (`workflow_panel/pane.rs`).
    pub(crate) workflow_pane: Entity<crate::workflow_panel::pane::WorkflowPane>,
    /// Everything a workflow can use, Sovra's own and what the connected apps can do.
    pub(crate) workflow_apps: std::rc::Rc<crate::workflow_panel::WorkflowApps>,
    /// Which workflows use each connected app, for its card under Connections.
    pub(crate) app_uses: crate::workflow_panel::used_by::AppUses,
    /// The questions workflows wait on (`workflow_panel/questions.rs`).
    pub(crate) workflow_questions: Entity<crate::workflow_panel::questions::Questions>,
    pub(crate) share_sheet: crate::group_share_sheet::GroupShareSheet,
    pub(crate) media_lightbox: Option<crate::media_lightbox::MediaLightbox>,
    pub(crate) media_playback: sovra_core::media_playback::MediaPlaybackState,
    pub(crate) media_preview_cache:
        std::collections::HashMap<String, sovra_core::media_playback::LoadedMediaPreview>,
    pub(crate) media_inline_requests: std::collections::HashMap<String, String>,
    pub(crate) media_inline_images:
        std::collections::HashMap<String, std::sync::Arc<gpui_kit::Image>>,
    pub(crate) media_preview_seq: u64,
    pub(crate) voice: crate::voice_view::VoiceUi,
    pub(crate) notifications_ui: crate::notifications_view::NotificationsUi,
    pub(crate) knowledge_map: crate::knowledge_map::MapView,
    pub(crate) explorer: crate::knowledge_explorer::ExplorerView,
    pub(crate) file_index: crate::file_index_view::FileIndexView,
    pub(crate) memory_view: Entity<crate::memory_view::MemoryView>,
    history_search_input: Entity<InputState>,
    pub(crate) rename_thread_input: Entity<InputState>,
    schedule_name_input: Entity<InputState>,
    schedule_cadence_input: Entity<InputState>,
    schedule_prompt_input: Entity<InputState>,
    schedule_form_open: bool,
    schedule_pending: Option<PendingSchedule>,
    pub(crate) schedule_error: Option<String>,
    schedule_reset_on_open: bool,
    schedule_scroll: gpui_kit::ScrollHandle,
    schedule_rows: crate::near_rows::NearRows,
    schedule_timeline_range: TimelineRange,
    advanced_signin: Entity<crate::advanced_signin::AdvancedSignIn>,
    advanced_signin_open: bool,
    /// True when Advanced sign-in was opened from inside a signed-in workspace,
    /// so Back returns directly to the workspace without flashing local sign-in.
    advanced_signin_return_workspace: bool,
    pub(crate) unlock: UnlockUi,
    /// True once post-unlock, post-auth workspace data loads have been dispatched.
    workspace_loaded: bool,
    /// Signing out took the saved chats out of the window, so the next sign-in asks for
    /// them. When Sovra starts or is unlocked they come by themselves.
    chats_put_away: bool,
    login_name_input: Entity<InputState>,
    login_create_account: bool,
    pub(crate) login_add_password: bool,
    login_email_input: Entity<InputState>,
    login_password_input: Entity<InputState>,
    login_confirm_password_input: Entity<InputState>,
    pub(crate) login_encrypt_enabled: bool,
    pub(crate) login_encrypt_unlock_mode: sovra_core::vault::UnlockMode,
    login_encrypt_passphrase_input: Entity<InputState>,
    login_encrypt_confirm_input: Entity<InputState>,
    /// Queued local encryption setup triggered immediately after `CreateAccount` signs in.
    pending_setup_encryption: Option<(String, sovra_core::vault::UnlockMode)>,
    vault_enabling_from_setup: bool,
    /// Auth field to focus on the next frame after an `AuthEvent::Failed`.
    pending_focus_auth_field: Option<sovra_core::auth::AuthField>,
    /// Focus the primary field once on arriving at `ScreenRoute::Login`.
    pending_focus_login: bool,
    /// Enter and live change subscriptions for the login and setup fields.
    _login_input_events: Vec<Subscription>,
    pub(crate) knowledge_times_open: bool,
    pub(crate) knowledge: crate::knowledge_view::KnowledgePage,
    pub(crate) pattern_place: crate::knowledge_view::PatternPlace,
    pub(crate) pattern_offer: Option<String>,
    pub(crate) pattern_added: Option<String>,
    pub(crate) knowledge_vocabulary_open: bool,
    pub(crate) knowledge_scroll: gpui_kit::ScrollHandle,
    /// The person or the group that is open on People, by its id.
    pub(crate) people_selected: Option<String>,
    /// "Find someone" on the People page; the list reads it as it renders.
    pub(crate) people_search_input: Entity<InputState>,
    /// Rows shown before "Show more"; reset whenever the search changes.
    pub(crate) people_shown: usize,
    /// `WhatsApp` group rows shown before "Show more"; reset with the search.
    pub(crate) people_groups_shown: usize,
    /// Counts address-book changes, so the People list knows when to search again.
    pub(crate) people_revision: u64,
    /// The conversation last reported to the runtime as the one on screen, so a paired
    /// phone reads the chat its typing goes into; sent again only when it changes.
    announced_open_chat: Option<String>,
    phone_navigation: crate::remote_control_view::PhoneNavigation,
    /// What the People page found last, and what was typed there for each person.
    pub(crate) people_page: crate::knowledge_view::PeopleListCache,
    _people_search_events: Subscription,
    pub(crate) chat_model_picker: Option<crate::composer::ChatModelPicker>,
    pub(crate) chat_group_picker: Option<crate::chat_group::ChatGroupPicker>,
    pub(crate) models: Entity<crate::ModelsView>,
    ai_tiers: Entity<crate::ai_tiers_view::AiTiersView>,
    pub(crate) team_view: Entity<crate::team_view::TeamView>,
    training_view: Entity<crate::training_view::TrainingView>,
    pub(crate) code_view: Entity<crate::code_view::CodeView>,
    artifacts_view: Entity<crate::artifacts_view::ArtifactsView>,
    decisions_view: Entity<crate::decisions_view::DecisionsView>,
    studio: studio::Studio,
    projects_view: Entity<crate::projects_view::ProjectsView>,
    /// The workflow beside this chat that the person's messages are not about: they
    /// took the mark off (`workflow_panel/about.rs`).
    pub(crate) not_about: Option<(String, sovra_core::workflows::WorkflowId)>,
    /// The chat the person went back to from a workflow that covered it, to write there
    /// (`workflow_panel/about.rs`).
    pub(crate) went_back: Option<crate::workflow_panel::WentBack>,
    /// The project a file was last dropped into from its chat. What came of
    /// it is said in that chat, and nowhere else.
    pub(crate) project_drop: Option<String>,
    records_view: Entity<crate::records_view::RecordsView>,
    /// Which of the Artifacts pages is showing.
    saved_page: SavedPage,
    /// The Google card on the Connections tab.
    google_card: Entity<crate::google_card::GoogleCard>,
    github_card: Entity<crate::github_card::GitHubCard>,
    microsoft_card: Entity<crate::microsoft_card::MicrosoftCard>,
    notebooklm_card: Entity<crate::notebooklm_card::NotebookLmCard>,
    _github_try_asking: Subscription,
    _notebooklm_try_asking: Subscription,
    /// The conversation, rendered as a cached view: composer cursor blinks, sidebar
    /// and timer updates reuse its last frame instead of laying out every message.
    pub(crate) transcript: Entity<crate::chat_view::Transcript>,
    /// The docked sidebar, rendered as a cached view: a batch of streamed words
    /// redraws the conversation, not every conversation row beside it.
    pub(crate) sidebar: Entity<crate::sidebar::Sidebar>,
    _sidebar_changes: [Subscription; 2],
    _workflow_pane_changes: [Subscription; 3],
    /// A program that reads the screen out is connected, as of this frame.
    pub(crate) read_aloud: bool,
    /// Redraws once a second while a turn runs, for the elapsed timer.
    turn_ticker: Option<Task<()>>,
    /// Last title handed to the OS, so it is only sent when the page changes.
    window_title: String,
    /// The window that shows this shell now; see [`Self::reattach`].
    window: AnyWindowHandle,
    /// Someone signed in or out with no window: empty the password box when one opens.
    forget_password: bool,
    /// The web pages the last window had, to open afresh in the next.
    open_again: Vec<WebPage>,
    file_picker: Option<Task<()>>,
    next_attachment_id: u64,
    _events: Task<()>,
    _composer_events: Subscription,
    _history_search_events: Subscription,
    _models_events: Subscription,
    _models_navigation: Subscription,
    _pi_navigation: Subscription,
    _share_sheet_request: Subscription,
    _models_tour: Subscription,
    _connection_navigation: Subscription,
    _show_local_ai: Subscription,
    _show_models: Subscription,
    _open_groups: Subscription,
    _open_workflow: Subscription,
    _install_phone: Subscription,
    _team_ask: Subscription,
    _try_asking: Subscription,
}

impl std::fmt::Debug for Shell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shell")
            .field("status", &self.state.runtime_status)
            .field("route", &self.state.route)
            .field("active_tab", &self.state.active_tab)
            .finish_non_exhaustive()
    }
}

impl Shell {
    /// Each live workspace needs its own namespace, supplied by the composition root.
    pub fn new(session_namespace: u128, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Root's native Tab bindings need an initial focus path before any input
        // has been clicked. The shell itself stays outside the tab order.
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        // Before the pages, so that one that knows a better place has the last word.
        let keyboard = crate::keyboard::KeyboardPlace::new(window, cx);
        let composer_placeholder = design::chrome(cx, ChromeKey::ChatComposerPlaceholder);
        let login_name_placeholder = design::chrome(cx, ChromeKey::LoginNamePlaceholder);
        let login_email_placeholder = design::chrome(cx, ChromeKey::LoginEmailPlaceholder);
        let login_password_placeholder = design::chrome(cx, ChromeKey::LoginPasswordPlaceholder);
        let composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(composer_placeholder)
                .auto_grow(1, crate::composer::MOST_LINES)
                .submit_on_enter(true)
        });
        let composer_events = cx.subscribe_in(
            &composer_input,
            window,
            |shell, _, event, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => shell.enter_in_message_box(window, cx),
                InputEvent::Change => {
                    let held = shell.composer_input.read(cx).value();
                    // Until a restored draft is drawn, the box holds another chat's text.
                    if shell.pending_composer_text.is_none() {
                        shell.phone_words.changed(&shell.state.session_id, &held);
                        shell.keep_not_typed(&held);
                    }
                    let writing = !held.is_empty();
                    if writing {
                        shell
                            .started_chat_drafts
                            .insert(shell.state.session_id.clone());
                    }
                    if writing && !std::mem::replace(&mut shell.writing, writing) {
                        shell.get_local_ai_ready(cx);
                    }
                    shell.writing = writing;
                    // The box draws the window again as it changes. What stands beside
                    // the chat says nothing about the message being written, so it is
                    // not told, and stays as it is for each letter.
                    shell.composer_changed(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {
                    shell.chat.composer_focused = matches!(event, InputEvent::Focus);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {}
            },
        );
        let skill_library = crate::skill_library::SkillLibrary::new(window, cx);
        let plugins = crate::plugin_browser::PluginBrowser::new(window, cx);
        let explorer = crate::knowledge_explorer::ExplorerView::new(window, cx);
        let file_index = crate::file_index_view::FileIndexView::new(window, cx);
        let history_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search chats…"));
        let history_search_events = cx.subscribe_in(
            &history_search_input,
            window,
            |shell, input, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    shell.state.set_history_search(&query);
                    cx.notify();
                }
            },
        );
        let rename_thread_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Conversation title"));
        let rename_events =
            cx.subscribe_in(&rename_thread_input, window, |shell, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Some(id) = shell.state.renaming_thread_id.clone()
                {
                    shell.commit_rename_thread(&id, cx);
                }
            });
        let schedule_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Morning Market Check"));
        let schedule_cadence_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("in 1 minute, or every weekday at 9")
        });
        let schedule_prompt_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Give me a short briefing of what's on today")
        });
        let advanced_signin = cx.new(|cx| crate::advanced_signin::AdvancedSignIn::new(window, cx));
        let unlock = UnlockUi::new(window, cx);
        let login_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(login_name_placeholder));
        let login_email_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(login_email_placeholder));
        let login_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(login_password_placeholder)
                .masked(true)
        });
        let login_confirm_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Confirm password")
                .masked(true)
        });
        let login_encrypt_passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Encryption passphrase (15+ characters)")
                .masked(true)
        });
        let login_encrypt_confirm_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Confirm encryption passphrase")
                .masked(true)
        });
        let login_input_events = vec![
            cx.subscribe_in(&login_name_input, window, |shell, _, event, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    }
                ) {
                    shell.submit_login_in(window, cx);
                }
            }),
            cx.subscribe_in(&login_email_input, window, |shell, _, event, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    }
                ) {
                    let creating = shell
                        .state
                        .auth
                        .creating_account(shell.login_create_account);
                    if !creating && shell.login_password_input.read(cx).value().is_empty() {
                        shell
                            .login_password_input
                            .read(cx)
                            .focus_handle(cx)
                            .focus(window, cx);
                    } else {
                        shell.submit_login_in(window, cx);
                    }
                }
            }),
            cx.subscribe_in(
                &login_password_input,
                window,
                |shell, _, event, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        let creating = shell
                            .state
                            .auth
                            .creating_account(shell.login_create_account);
                        if creating
                            && !shell.login_password_input.read(cx).value().is_empty()
                            && shell
                                .login_confirm_password_input
                                .read(cx)
                                .value()
                                .is_empty()
                        {
                            shell
                                .login_confirm_password_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            shell.submit_login_in(window, cx);
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &login_confirm_password_input,
                window,
                |shell, _, event, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => shell.submit_login_in(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &login_encrypt_passphrase_input,
                window,
                |shell, _, event, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        if !shell
                            .login_encrypt_passphrase_input
                            .read(cx)
                            .value()
                            .is_empty()
                            && shell
                                .login_encrypt_confirm_input
                                .read(cx)
                                .value()
                                .is_empty()
                        {
                            shell
                                .login_encrypt_confirm_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            shell.submit_login_in(window, cx);
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &login_encrypt_confirm_input,
                window,
                |shell, _, event, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => shell.submit_login_in(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
        ];
        let people_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find someone by name or number"));
        let people_search_events =
            cx.subscribe_in(&people_search_input, window, |shell, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    shell.people_shown = sovra_core::PEOPLE_PAGE;
                    shell.people_groups_shown = sovra_core::PEOPLE_PAGE;
                    shell.people_page.searched();
                    cx.notify();
                }
            });

        let events = cx.global::<RuntimeClient>().0.events();
        let models = cx.new(|cx| crate::ModelsView::new(window, cx));
        let ai_tiers = {
            let models = models.clone();
            cx.new(|cx| crate::ai_tiers_view::AiTiersView::new(models, window, cx))
        };
        // Models draws it under the chat AI.
        models.update(cx, |models, _| models.ai_tiers = Some(ai_tiers.downgrade()));
        let memory_view =
            cx.new(|cx| crate::memory_view::MemoryView::new(models.clone(), window, cx));
        let models_navigation = cx.subscribe_in(
            &models,
            window,
            |shell, _, _: &crate::models_view::GoToChat, window, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.return_to_message_box(window, cx);
            },
        );
        let pi_navigation = cx.subscribe_in(
            &models,
            window,
            |shell, _, pi: &crate::models_view::GoToPiChat, window, cx| {
                shell.start_new_chat(window, cx);
                shell.select_tab(NavTab::Chat, cx);
                if sovra_core::raspberry_pi::board(&pi.setup.board_id).is_none() {
                    return;
                }
                sovra_core::raspberry_pi::begin_chat(
                    &mut shell.state,
                    &pi.service_id,
                    &pi.setup.board_id,
                );
                let client = &cx.global::<RuntimeClient>().0;
                let _ = client.send(Command::Mcp(
                    sovra_core::mcp::McpCommand::SelectRaspberryPi {
                        service_id: pi.service_id.clone(),
                        session_id: shell.state.session_id.clone(),
                    },
                ));
                let _ = client.send(Command::Mcp(sovra_core::mcp::McpCommand::CallTool {
                    service_id: pi.service_id.clone(),
                    tool: "connect_device".into(),
                    arguments: serde_json::json!({}),
                    session_id: Some(shell.state.session_id.clone()),
                }));
                shell.persist_active_thread(cx);
                shell.refresh(cx);
                shell.return_to_message_box(window, cx);
            },
        );
        let open_groups = cx.subscribe(
            &models,
            |shell, _, _: &crate::models_view::OpenGroups, cx| {
                shell.select_tab(NavTab::Groups, cx);
            },
        );
        let open_workflow = cx.subscribe(
            &models,
            |shell, _, open: &crate::models_view::OpenWorkflow, cx| {
                shell.open_workflow(open.0.clone(), cx);
            },
        );
        let share_sheet_request = cx.subscribe_in(
            &models,
            window,
            |shell, _, req: &crate::models_view::OpenShareSheet, window, cx| {
                shell.open_share_sheet(req.0.clone(), window, cx);
            },
        );
        let install_phone = cx.subscribe(
            &models,
            |shell, _, event: &crate::phone_install_view::InstallPhone, cx| {
                shell.check_phone_release(event.0, cx);
            },
        );
        let models_tour = cx.subscribe(
            &models,
            |shell, _, _: &crate::models_view::StartSystemTour, cx| {
                shell.start_system_tour(cx);
            },
        );
        let connection_navigation = cx.subscribe_in(
            &models,
            window,
            |shell, _, open: &crate::models_view::OpenConnections, window, cx| {
                shell.present_connections(open.kind, open.keep_editor, window, cx);
            },
        );
        let show_local_ai = cx.subscribe_in(
            &models,
            window,
            |shell, _, _: &crate::models_view::ShowLocalAi, window, cx| {
                shell.show_local_ai(window, cx);
            },
        );
        let show_models = cx.subscribe(
            &models,
            |shell, _, _: &crate::models_view::ShowModels, cx| {
                shell.select_tab(NavTab::Models, cx);
            },
        );
        let models_events = cx.observe(&models, |shell, models, cx| {
            let settings_open = models.read(cx).settings_open;
            if settings_open && shell.state.active_tab == NavTab::Models {
                shell.state.select_tab(NavTab::Settings);
                cx.notify();
            } else if !settings_open && shell.state.active_tab == NavTab::Settings {
                shell.state.select_tab(NavTab::Models);
                cx.notify();
            } else if shell.state.active_tab == NavTab::Schedules {
                // Its rows say whether a task waits for the Web search switch.
                cx.notify();
            }
        });
        let task = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                // Streamed tokens arrive far faster than frames. Wait out one frame
                // (~8ms, imperceptible) and fold everything that queued meanwhile into
                // a single update, so each frame costs at most one state change, one
                // Markdown append and one background parse. Other events apply at once.
                if matches!(
                    event,
                    sovra_core::Event::AgentChunk { .. }
                        | sovra_core::Event::AgentThinkingChunk { .. }
                        | sovra_core::Event::Code(sovra_core::code::CodeEvent::Delta { .. })
                ) {
                    cx.background_executor().timer(FRAME_BUDGET).await;
                }
                let mut batch = vec![event];
                for _ in 1..1024 {
                    let Ok(event) = events.try_recv() else {
                        break;
                    };
                    match (&event, batch.last_mut()) {
                        (
                            sovra_core::Event::AgentChunk { session_id, text },
                            Some(sovra_core::Event::AgentChunk {
                                session_id: previous_session,
                                text: previous_text,
                            }),
                        ) if previous_session == session_id => previous_text.push_str(text),
                        (
                            sovra_core::Event::AgentThinkingChunk {
                                session_id,
                                text,
                                elapsed_ms,
                            },
                            Some(sovra_core::Event::AgentThinkingChunk {
                                session_id: previous_session,
                                text: previous_text,
                                elapsed_ms: previous_elapsed,
                            }),
                        ) if previous_session == session_id => {
                            previous_text.push_str(text);
                            *previous_elapsed = *elapsed_ms;
                        }
                        (
                            sovra_core::Event::Code(sovra_core::code::CodeEvent::Delta {
                                session_id,
                                thinking,
                                text,
                            }),
                            Some(sovra_core::Event::Code(sovra_core::code::CodeEvent::Delta {
                                session_id: previous_session,
                                thinking: previous_thinking,
                                text: previous_text,
                            })),
                        ) if previous_session == session_id && previous_thinking == thinking => {
                            previous_text.push_str(text);
                        }
                        _ => batch.push(event),
                    }
                }
                let remote_requests = batch
                    .iter()
                    .filter_map(|event| {
                        if let sovra_core::Event::RemoteControl(event) = event
                            && matches!(
                                event.as_ref(),
                                sovra_core::remote_control::RemoteEvent::UiRequest { .. }
                            )
                        {
                            Some((**event).clone())
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>();
                let development_requests = batch
                    .iter()
                    .filter_map(|event| match event {
                        sovra_core::Event::Development(
                            sovra_core::development::DevelopmentEvent::UiRequest {
                                generation,
                                request_id,
                                request,
                                deadline,
                            },
                        ) => Some((generation.clone(), *request_id, request.clone(), *deadline)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                // News for the computer's own notifications, and an installer
                // waiting for Sovra to close; both need the window, after the batch.
                let mut alerts = batch
                    .iter()
                    .filter_map(|event| match event {
                        sovra_core::Event::Notifications(
                            sovra_core::notifications::NotificationEvent::Alert(alert),
                        ) => Some(alert.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                if let Some(inbox) = batch.iter().rev().find_map(|event| match event {
                    sovra_core::Event::Notifications(
                        sovra_core::notifications::NotificationEvent::Inbox(inbox),
                    ) => Some(inbox),
                    _ => None,
                }) {
                    cx.update(|cx| crate::system_notices::reconcile(inbox, &mut alerts, cx));
                }
                // What keeps Sovra running, and requests to show or stop it. They act
                // on the window itself, so they wait until the shell is free.
                let presence = batch
                    .iter()
                    .filter_map(|event| match event {
                        sovra_core::Event::Presence(event) => Some(event.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let quit_to_install = batch.iter().any(|event| {
                    matches!(
                        event,
                        sovra_core::Event::Updates(
                            sovra_core::updates::UpdateEvent::QuitToInstall { .. }
                        )
                    )
                });
                let clear_login_password = batch.iter().any(|event| {
                    matches!(
                        event,
                        sovra_core::Event::Auth(
                            sovra_core::AuthEvent::SignedIn { .. }
                                | sovra_core::AuthEvent::SignedOut
                        )
                    )
                });
                let clear_unlock_inputs = batch.iter().any(|event| {
                    matches!(
                        event,
                        sovra_core::Event::Vault(sovra_core::VaultEvent::Unlocked)
                    )
                });
                let mut return_from_google = false;
                let applied = this.update(cx, |shell, cx| {
                    // The meter updates ten times a second. A standalone recording snapshot
                    // only needs the composer redrawn. Mixed batches follow the normal path.
                    if let [sovra_core::Event::Voice(event @ sovra_core::voice::VoiceEvent::Changed(state))] = batch.as_slice()
                        && state.activity == sovra_core::voice::VoiceActivity::Recording
                    {
                        shell.observe_voice(event, cx);
                        cx.notify();
                        return;
                    }
                    let mut changed = batch
                        .iter()
                        .map(|event| redraw(event, shell.state.active_tab, &shell.state.code))
                        .max()
                        .unwrap_or(Redraw::Everything);
                    // The first words of a conversation take the welcome block
                    // away, which the shell draws. (The code panel reads code
                    // cards, and those arrive as their own events.) Another page has
                    // no such block, and the words of another chat change nothing there.
                    if changed == Redraw::Conversation
                        && shell.state.showing_chat()
                        && shell.state.messages.is_empty()
                    {
                        changed = Redraw::Everything;
                    }
                    shell.state.observe_time(wall_time());
                    let mut threads_to_persist = std::collections::BTreeSet::new();
                    let mut steps_to_persist = std::collections::BTreeSet::new();
                    let mut prefetch_media = false;
                    for event in batch {
                        if let sovra_core::Event::Voice(event) = &event {
                            shell.observe_voice(event, cx);
                        }
                        shell.observe_knowledge_map(&event, cx);
                        if let sovra_core::Event::MapTileLoaded { coord, png } = &event
                            && shell
                                .chat
                                .maps
                                .borrow_mut()
                                .on_tile_loaded(*coord, png.clone())
                        {
                            cx.notify();
                        }
                        shell.observe_search(&event, cx);
                        let memory_visible = shell.state.active_tab == NavTab::Knowledge
                            && shell
                                .knowledge
                                .shows(crate::knowledge_view::KnowledgePlace::AboutYou);
                        if let sovra_core::Event::Memory(event) = &event {
                            shell.observe_newest_details(event, cx);
                        }
                        if let sovra_core::Event::Memory(sovra_core::MemoryEvent::Processed(job)) =
                            &event
                        {
                            shell
                                .memory_view
                                .update(cx, |view, cx| view.captured(job, memory_visible, cx));
                        }
                        if matches!(
                            &event,
                            sovra_core::Event::Memory(
                                sovra_core::MemoryEvent::SourceSaved { .. }
                                    | sovra_core::MemoryEvent::Queued { .. }
                                    | sovra_core::MemoryEvent::Status(
                                        sovra_core::MemoryStatus::Working
                                            | sovra_core::MemoryStatus::Paused
                                    )
                            )
                        ) {
                            shell
                                .memory_view
                                .update(cx, |view, cx| view.capture_activity(memory_visible, cx));
                        }
                        if let sovra_core::Event::Memory(sovra_core::MemoryEvent::Semantic(
                            status,
                        )) = &event
                        {
                            shell
                                .memory_view
                                .update(cx, |view, cx| view.apply_semantic(status, cx));
                        }
                        if let sovra_core::Event::Memory(sovra_core::MemoryEvent::Review(event)) =
                            &event
                        {
                            let reset_scroll = shell.memory_view.update(cx, |view, cx| {
                                let reset_scroll = view.apply(event, cx);
                                view.refresh_captured(memory_visible, cx);
                                reset_scroll
                            });
                            if reset_scroll && memory_visible {
                                shell.back_to_top_of(
                                    crate::knowledge_view::KnowledgePlace::AboutYou,
                                );
                            }
                        }
                        if let sovra_core::Event::FileIndex(event) = &event {
                            let discoveries_changed = match event {
                                sovra_core::file_index::IndexEvent::Discoveries(Ok(summary)) => {
                                    let previous = shell
                                        .file_index
                                        .state
                                        .discoveries
                                        .as_ref()
                                        .and_then(|r| r.as_ref().ok());
                                    !summary.working
                                        || (!shell.file_index.state.knowledge_browser.loading
                                            && previous.is_none_or(|old| {
                                                old.predicates != summary.predicates
                                            }))
                                }
                                _ => false,
                            };
                            let update_graph = discoveries_changed
                                && shell.state.active_tab == NavTab::Knowledge
                                && shell
                                    .knowledge
                                    .shows(crate::knowledge_view::KnowledgePlace::Map)
                                && shell.file_index.can_refresh_relationships();
                            shell.file_index.apply(event);
                            let links_changed = update_graph
                                || matches!(
                                    event,
                                    sovra_core::file_index::IndexEvent::KnowledgeReviewed {
                                        accepted: true,
                                        ..
                                    }
                                );
                            shell.links_after_event(links_changed, cx);
                        }
                        if let sovra_core::Event::Chrome(status) = &event {
                            shell.plugins.note_chrome(status);
                            shell
                                .skill_menu
                                .connector_installing
                                .remove(&sovra_core::skills::ConnectorId::Chrome);
                            shell
                                .skill_menu
                                .connector_errors
                                .remove(&sovra_core::skills::ConnectorId::Chrome);
                            shell.skill_menu.notice = None;
                            shell.refresh(cx);
                        }
                        if let sovra_core::Event::Plugins(event) = &event {
                            shell.plugins.state.apply(event);
                            match event {
                                // A re-enable publishes the updated library without an Added event.
                                sovra_core::plugins::PluginEvent::Loaded(library) => {
                                    for connector in [
                                        sovra_core::skills::ConnectorId::Supabase,
                                        sovra_core::skills::ConnectorId::RaspberryPi,
                                    ] {
                                        if connector.official_plugin().is_some_and(|plugin| {
                                            plugin.installed_in(library).is_ok_and(|item| item.is_some())
                                        }) {
                                            shell
                                                .skill_menu
                                                .connector_installing
                                                .remove(&connector);
                                            shell.skill_menu.connector_errors.remove(&connector);
                                        }
                                    }
                                }
                                sovra_core::plugins::PluginEvent::Error(msg) => {
                                    for connector in [
                                        sovra_core::skills::ConnectorId::Supabase,
                                        sovra_core::skills::ConnectorId::RaspberryPi,
                                    ] {
                                        if shell
                                            .skill_menu
                                            .connector_installing
                                            .remove(&connector)
                                        {
                                            shell
                                                .skill_menu
                                                .connector_errors
                                                .insert(connector, msg.clone());
                                        }
                                    }
                                }
                                _ => {}
                            }
                            shell.observe_workspace_install(event, cx);
                            if let sovra_core::plugins::PluginEvent::Workspace(event) = event {
                                shell.plugin_workspace_event(event, cx);
                            }
                        }
                        if let sovra_core::Event::Skills(event) = &event {
                            if let sovra_core::skills::SkillEvent::Found { message, offer } = event
                            {
                                shell.skill_library.notice.clone_from(message);
                                shell.skill_menu.notice = Some(message.clone());
                                shell.pattern_answered(message, offer.as_deref());
                            } else if let sovra_core::skills::SkillEvent::Workflows(workflows) =
                                event
                            {
                                // Whatever Skills says at the moment is about something else.
                                shell.skills.set_workflows(workflows.clone());
                            } else {
                                shell.skill_library.notice = match shell.skills.apply(event) {
                                    Ok(issues) => issues.join("\n"),
                                    Err(error) => error.to_string(),
                                };
                                shell.pattern_helper_heard(event);
                                if shell.voice.say_panel != crate::voice_view::SayPanel::Inactive
                                    && !shell.say_enabled()
                                {
                                    shell.voice.say_panel = crate::voice_view::SayPanel::Inactive;
                                    shell.voice.open = false;
                                    shell.voice.selected_message = None;
                                    if shell.voice.state.message_id.as_deref()
                                        == Some(crate::voice_view::SAY_PLAYBACK_ID)
                                    {
                                        shell.voice_command(sovra_core::voice::VoiceCommand::Stop, cx);
                                    }
                                }
                                shell.skill_library.observe_save(event, cx);
                            }
                        }
                        if let sovra_core::Event::FilePrepared(prepared) = &event {
                            let applied = shell
                                .state
                                .file_drafts
                                .get_mut(&prepared.session_id)
                                .is_some_and(|draft| draft.apply(prepared));
                            if !applied {
                                let _ = cx.global::<RuntimeClient>().0.send(Command::Files(
                                    sovra_core::files::FileCommand::Discard {
                                        id: prepared.id.clone(),
                                    },
                                ));
                            }
                        }
                        // Settings reads the host and rules; calls stay in the chat state.
                        if let sovra_core::Event::Terminal(
                            event @ (sovra_core::terminal::TerminalEvent::Ready { .. }
                            | sovra_core::terminal::TerminalEvent::PolicyChanged(_)
                            | sovra_core::terminal::TerminalEvent::Notice(_)),
                        ) = &event
                        {
                            shell.models.update(cx, |models, cx| {
                                models.terminal.apply(event);
                                cx.notify();
                            });
                        }
                        if let sovra_core::Event::PhoneInstall(event) = &event {
                            shell.phone_install.apply(event);
                        }
                        // A phone that watches asks several times a second, and
                        // asking changes nothing that Settings shows.
                        if let sovra_core::Event::RemoteControl(event) = &event
                            && !matches!(
                                **event,
                                sovra_core::remote_control::RemoteEvent::UiRequest { .. }
                            )
                        {
                            shell.models.update(cx, |models, cx| {
                                models.remote_control.apply(event);
                                if matches!(
                                    event.as_ref(),
                                    sovra_core::remote_control::RemoteEvent::State(_)
                                ) && models.remote_forgotten_phone.is_some_and(|device| {
                                    !models
                                        .remote_control
                                        .phones
                                        .iter()
                                        .any(|phone| phone.device == device)
                                }) {
                                    models.remote_forgotten_phone = None;
                                }
                                cx.notify();
                            });
                        }
                        if let sovra_core::Event::Development(event) = &event
                            && !matches!(
                                event,
                                sovra_core::development::DevelopmentEvent::UiRequest { .. }
                            )
                        {
                            shell.models.update(cx, |models, cx| {
                                models.development.apply(event);
                                cx.notify();
                            });
                        }
                        if let sovra_core::Event::Updates(event) = &event {
                            shell.models.update(cx, |models, cx| {
                                models.updates.apply(event);
                                cx.notify();
                            });
                        }
                        if let sovra_core::Event::Ready { version } = &event {
                            shell.models.update(cx, |models, cx| {
                                if models.updates.current.is_empty() {
                                    models.updates.current.clone_from(version);
                                    cx.notify();
                                }
                            });
                        }
                        if let sovra_core::Event::Models(event) = &event {
                            shell
                                .models
                                .update(cx, |models, cx| models.apply(event, cx));
                        }
                        if let sovra_core::Event::Connections(event) = &event {
                            shell.models.update(cx, |models, cx| {
                                models.connections.apply(event);
                                cx.notify();
                            });
                        }
                        if let sovra_core::Event::Mcp(event) = &event {
                            shell.apps_heard(event, cx);
                            if let sovra_core::mcp::McpEvent::OpenSignIn { url, .. } = event {
                                // The address comes from a service: only a secure
                                // page, or one on this computer, is ever opened.
                                if sign_in_url_is_safe(url) {
                                    cx.open_url(url);
                                } else {
                                    tracing::warn!("refused to open a sign-in page that is not secure");
                                }
                            }
                            shell.models.update(cx, |models, cx| {
                                models.services.apply(event);
                                if let sovra_core::mcp::McpEvent::RaspberryPiPairing(pairing) = event {
                                    models.services_screen.pi.pairing.apply(pairing);
                                    match &models.services_screen.pi.pairing.phase {
                                        sovra_core::raspberry_pi::PairingPhase::Failed(_) => models.services_screen.pi.pending_chat = None,
                                        sovra_core::raspberry_pi::PairingPhase::Connected => models.services_screen.mode = crate::service_connect_view::AddMode::Closed,
                                        sovra_core::raspberry_pi::PairingPhase::Idle | sovra_core::raspberry_pi::PairingPhase::Checking | sovra_core::raspberry_pi::PairingPhase::ConfirmIdentity { .. } => {}
                                    }
                                }
                                if let sovra_core::mcp::McpEvent::RaspberryPiDiscovery(discovery) =
                                    event
                                {
                                    models.services_screen.pi.discovery.apply(discovery);
                                }
                                if let sovra_core::mcp::McpEvent::Upsert(service) = event
                                    && service.phase == sovra_core::mcp::McpPhase::Connected
                                    && sovra_core::raspberry_pi::service_setup(service)
                                        .as_ref()
                                        .is_some_and(|setup| {
                                            models.services_screen.pi.pending_chat.as_ref()
                                                == Some(setup)
                                        })
                                    && let Some(setup) =
                                        models.services_screen.pi.pending_chat.take()
                                {
                                    cx.emit(crate::models_view::GoToPiChat {
                                        service_id: service.id.clone(),
                                        setup,
                                    });
                                }
                                // "Open a chat when it connects" belongs to one attempt:
                                // a failed, switched-off or removed service ends it.
                                let pending = &mut models.services_screen.pi.pending_chat;
                                match event {
                                    sovra_core::mcp::McpEvent::Upsert(service)
                                        if (service.phase == sovra_core::mcp::McpPhase::Failed
                                            || !service.enabled)
                                            && sovra_core::raspberry_pi::service_setup(service)
                                                .as_ref()
                                                .is_some_and(|setup| pending.as_ref() == Some(setup)) =>
                                    {
                                        *pending = None;
                                    }
                                    sovra_core::mcp::McpEvent::Removed { .. }
                                    | sovra_core::mcp::McpEvent::Loaded(_) => *pending = None,
                                    _ => {}
                                }
                                models.services_screen.pi.results.apply(event);
                                let services = &models.services;
                                models
                                    .services_screen
                                    .pi
                                    .gpio_maps
                                    .retain(|id| services.service(id).is_some());
                                cx.notify();
                            });
                            shell.workflow_apps_follow(cx);
                        }
                        if matches!(
                            event,
                            sovra_core::Event::AgentResponseStarted { .. }
                                | sovra_core::Event::AgentCompleted { .. }
                                | sovra_core::Event::AgentError { .. }
                                | sovra_core::Event::AgUiSurface { .. }
                                | sovra_core::Event::ChatTitleGenerated { .. }
                                // Which group an answer used is kept with its question.
                                | sovra_core::Event::ChatGroup(
                                    sovra_core::chat_group::ChatGroupEvent::Using { .. }
                                )
                                | sovra_core::Event::Memory(
                                    sovra_core::MemoryEvent::SourceSaved { .. }
                                )
                                | sovra_core::Event::AgUi {
                                    event: sovra_core::AgUiEvent::TextMessageEnd { .. }
                                        | sovra_core::AgUiEvent::RunFinished { .. }
                                        | sovra_core::AgUiEvent::RunError { .. },
                                    ..
                                }
                        ) && let Some(session) = event.session_id()
                        {
                            threads_to_persist.insert(session.to_owned());
                        }
                        // Each step, too: it is what a person goes by when Sovra is
                        // closed before the reply is finished.
                        if let sovra_core::Event::AgUi {
                            session_id,
                            event: sovra_core::AgUiEvent::ActivitySnapshot {
                                activity: sovra_core::LiveActivity::Work(_),
                                ..
                            },
                        } = &event
                        {
                            steps_to_persist.insert(session_id.clone());
                        }
                        let completed_session = match &event {
                            sovra_core::Event::AgentCompleted { session_id }
                            | sovra_core::Event::AgUi {
                                session_id,
                                event: sovra_core::AgUiEvent::RunFinished { .. },
                            } => Some(session_id.clone()),
                            _ => None,
                        };
                        if let sovra_core::Event::Training(event) = &event {
                            shell
                                .training_view
                                .update(cx, |view, cx| view.apply(event, cx));
                        }
                        if let sovra_core::Event::Schedule(event) = &event {
                            shell.observe_schedule_save(event);
                            // The runtime reports this computer's zone with the
                            // schedules list; pages with their own state get it too.
                            if let sovra_core::ScheduleEvent::Snapshot { zone, .. } = event {
                                shell
                                    .memory_view
                                    .update(cx, |view, cx| view.set_zone(zone.clone(), cx));
                                shell
                                    .decisions_view
                                    .update(cx, |view, cx| view.set_zone(zone.clone(), cx));
                                shell
                                    .records_view
                                    .update(cx, |view, cx| view.set_zone(zone.clone(), cx));
                            }
                        }
                        if let sovra_core::Event::Screens(event) = &event {
                            shell.screen_event(event, cx);
                        }
                        if let sovra_core::Event::Artifacts(event) = &event {
                            if let Some((_, view)) = &shell.plugins.workspace {
                                view.update(cx, |view, cx| view.artifact_event(event, cx));
                            }
                            shell
                                .artifacts_view
                                .update(cx, |view, cx| view.artifact_event(event, cx));
                        }
                        if let sovra_core::Event::Decisions(event) = &event {
                            shell
                                .decisions_view
                                .update(cx, |view, cx| view.apply(event, cx));
                        }
                        if let sovra_core::Event::Records(event) = &event {
                            shell
                                .records_view
                                .update(cx, |view, cx| view.apply(event, cx));
                        }
                        if let sovra_core::Event::Artifacts(
                            sovra_core::artifacts::ArtifactEvent::Deployed { url, .. },
                        ) = &event
                            && !crate::remote_control_view::is_remote_input(cx)
                        {
                            cx.open_url(url);
                        }
                        if let sovra_core::Event::MediaPlayback(
                            sovra_core::media_playback::MediaPlaybackEvent::State(playback_state),
                        ) = &event
                        {
                            shell.media_playback = playback_state.clone();
                        }
                        if let sovra_core::Event::MediaPreviewLoaded { request_id, result } =
                            &event
                        {
                            shell.handle_media_preview_loaded(request_id, result.clone(), cx);
                        }
                        if matches!(&event, sovra_core::Event::ChatHistoryLoaded { .. })
                            || matches!(
                                &event,
                                sovra_core::Event::AgUiSurface {
                                    session_id,
                                    widget: sovra_core::AgUiWidget::MediaItem(item),
                                } if *session_id == shell.state.session_id
                                    && item.media_kind == sovra_core::chat_media::ChatMediaKind::Image
                            )
                        {
                            prefetch_media = true;
                        }
                        // The chat helper read the message and understood the person
                        // wants to make software: take them to Code's Start page, as
                        // words caught before sending do. Only from the chat they are
                        // looking at; elsewhere the card waits in that chat.
                        if let sovra_core::Event::AgUiSurface {
                            session_id,
                            widget: sovra_core::AgUiWidget::CodeOffer(offer),
                        } = &event
                            && *session_id == shell.state.session_id
                            && shell.state.showing_chat()
                        {
                            let project = shell.state.project_offered(offer);
                            let chat_pi = shell.chat_pi_reference();
                            shell.route_project(project, chat_pi.as_ref(), cx);
                        }
                        // Google's consent page opens in the person's own browser.
                        if let sovra_core::Event::Google(event) = &event {
                            if let sovra_core::google::GoogleEvent::Changed(_) = event {
                                shell
                                    .skill_menu
                                    .connector_installing
                                    .remove(&sovra_core::skills::ConnectorId::Google);
                                shell
                                    .skill_menu
                                    .connector_errors
                                    .remove(&sovra_core::skills::ConnectorId::Google);
                            } else if let sovra_core::google::GoogleEvent::Notice(msg) = event {
                                shell
                                    .skill_menu
                                    .connector_installing
                                    .remove(&sovra_core::skills::ConnectorId::Google);
                                shell
                                    .skill_menu
                                    .connector_errors
                                    .insert(sovra_core::skills::ConnectorId::Google, msg.clone());
                            }
                            if let sovra_core::google::GoogleEvent::OpenSignIn { .. } = event {
                                let _ = cx.global::<RuntimeClient>().0.send(Command::Google(sovra_core::google::GoogleCommand::OpenSignInPage));
                            }
                            // The catalogue reads its own copy. The shell state
                            // still folds the same event below.
                            shell.models.update(cx, |models, cx| {
                                models.google.apply(event);
                                cx.notify();
                            });
                        }
                        if let sovra_core::Event::Microsoft(event) = &event {
                            if let sovra_core::microsoft::MicrosoftEvent::Changed(_) = event {
                                shell
                                    .skill_menu
                                    .connector_installing
                                    .remove(&sovra_core::skills::ConnectorId::Microsoft);
                                shell
                                    .skill_menu
                                    .connector_errors
                                    .remove(&sovra_core::skills::ConnectorId::Microsoft);
                            } else if let sovra_core::microsoft::MicrosoftEvent::Notice(msg) = event
                            {
                                shell
                                    .skill_menu
                                    .connector_installing
                                    .remove(&sovra_core::skills::ConnectorId::Microsoft);
                                shell.skill_menu.connector_errors.insert(
                                    sovra_core::skills::ConnectorId::Microsoft,
                                    msg.clone(),
                                );
                            }
                            if let sovra_core::microsoft::MicrosoftEvent::OpenSignIn { url } = event
                            {
                                cx.open_url(url);
                            }
                            shell.models.update(cx, |models, cx| {
                                models.microsoft.apply(event);
                                cx.notify();
                            });
                            shell.microsoft_card.update(cx, |_, cx| cx.notify());
                        }
                        if let sovra_core::Event::Storage(event) = &event {
                            shell.models.update(cx, |models, cx| {
                                models.storage.apply(event);
                                models.storage_changed();
                                cx.notify();
                            });
                        }
                        // GitHub's page opens with the code already on the clipboard.
                        if let sovra_core::Event::GitHub(event) = &event {
                            if let sovra_core::github::GitHubEvent::Changed { .. } = event {
                                shell
                                    .skill_menu
                                    .connector_installing
                                    .remove(&sovra_core::skills::ConnectorId::GitHub);
                                shell
                                    .skill_menu
                                    .connector_errors
                                    .remove(&sovra_core::skills::ConnectorId::GitHub);
                            } else if let sovra_core::github::GitHubEvent::Notice(msg) = event {
                                shell
                                    .skill_menu
                                    .connector_installing
                                    .remove(&sovra_core::skills::ConnectorId::GitHub);
                                shell
                                    .skill_menu
                                    .connector_errors
                                    .insert(sovra_core::skills::ConnectorId::GitHub, msg.clone());
                            }
                            if let sovra_core::github::GitHubEvent::OpenSignIn { url, code } = event
                            {
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                    code.clone(),
                                ));
                                cx.open_url(url);
                            }
                            shell.models.update(cx, |models, cx| {
                                models.github.apply(event);
                                cx.notify();
                            });
                        }
                        // NotebookLM's sign-in opens in the person's own browser using an
                        // isolated connection separate from consumer Google.
                        if let sovra_core::Event::NotebookLm(event) = &event {
                            if let sovra_core::notebooklm::NotebookLmEvent::Changed(_) = event {
                                shell
                                    .skill_menu
                                    .connector_installing
                                    .remove(&sovra_core::skills::ConnectorId::NotebookLm);
                                shell
                                    .skill_menu
                                    .connector_errors
                                    .remove(&sovra_core::skills::ConnectorId::NotebookLm);
                            } else if let sovra_core::notebooklm::NotebookLmEvent::Notice(msg) =
                                event
                            {
                                shell
                                    .skill_menu
                                    .connector_installing
                                    .remove(&sovra_core::skills::ConnectorId::NotebookLm);
                                shell.skill_menu.connector_errors.insert(
                                    sovra_core::skills::ConnectorId::NotebookLm,
                                    msg.clone(),
                                );
                            }
                            if let sovra_core::notebooklm::NotebookLmEvent::OpenSignIn { url } =
                                event
                            {
                                cx.open_url(url);
                            }
                            shell.models.update(cx, |models, cx| {
                                models.notebooklm.apply(event);
                                cx.notify();
                            });
                            shell.notebooklm_card.update(cx, |_, cx| cx.notify());
                        }
                        if matches!(event, sovra_core::Event::Ready { .. }) {
                            // Gate startup: check local vault & sign-in first.
                            // Workspace data loads wait until unlocked and signed in.
                            let client = &cx.global::<RuntimeClient>().0;
                            let _ = client.send(Command::Vault(sovra_core::VaultCommand::Load));
                            let _ = client.send(Command::Auth(sovra_core::AuthCommand::Load));
                        }
                        if let sovra_core::Event::Vault(vault_event) = &event {
                            shell.models.update(cx, |models, cx| {
                                models.security_settings.update(cx, |view, cx| {
                                    view.observed_vault(vault_event, cx);
                                });
                            });
                            match vault_event {
                                sovra_core::VaultEvent::Locked => {
                                    shell.workspace_loaded = false;
                                    shell.notifications_ui.open = false;
                                    shell.history_overlay_open = false;
                                    shell.unlock.pending_focus_passphrase = true;
                                    shell.close_plugin_workspace();
                                    shell.forget_workflows(cx);
                                }
                                sovra_core::VaultEvent::RecoveryKeyReady { .. } => {
                                    shell.unlock.recovery_saved_checked = false;
                                    shell.unlock.recovery_copied = false;
                                }
                                sovra_core::VaultEvent::Unlocked => {
                                    shell.unlock.local_error = None;
                                    shell.unlock.recovery_mode = false;
                                }
                                sovra_core::VaultEvent::Status(status) => {
                                    if status.locked {
                                        shell.unlock.pending_focus_passphrase = true;
                                    }
                                }
                                sovra_core::VaultEvent::Failed { .. } => {
                                    if shell.state.route == ScreenRoute::Unlock {
                                        shell.unlock.pending_focus_passphrase =
                                            !shell.unlock.recovery_mode;
                                    }
                                }
                            }
                        }
                        // The Groups tab renders this computer's group and its knowledge.
                        // The pages that only read a group event see it here;
                        // the Groups page takes the event itself at the end of
                        // this pass, so its notes and roster are not copied.
                        if let sovra_core::Event::Group(event) = &event {
                            shell.chat.share.apply(event);
                            shell.share_sheet.apply_group_event(event);
                            shell
                                .projects_view
                                .update(cx, |view, cx| view.group_event(event, cx));
                            shell
                                .artifacts_view
                                .update(cx, |view, cx| view.group_event(event, cx));
                            shell
                                .team_view
                                .update(cx, |view, cx| view.group_event(event, cx));
                            shell.skill_library.group_event(event);
                        }
                        if let sovra_core::Event::Teams(event) = &event {
                            shell
                                .team_view
                                .update(cx, |view, cx| view.team_event(event, cx));
                        }
                        if let sovra_core::Event::Auth(sovra_core::AuthEvent::Server(state)) = &event {
                            shell.models.update(cx, |view, cx| {
                                view.server_settings.update(cx, |view, cx| view.observed(state, cx));
                            });
                        }
                        if let sovra_core::Event::Auth(auth_event) = &event {
                            shell.models.update(cx, |models, cx| {
                                models.security_settings.update(cx, |view, cx| {
                                    view.observed_auth(auth_event, cx);
                                });
                            });
                            match auth_event {
                                sovra_core::AuthEvent::SignedIn { .. } => {
                                    return_from_google = matches!(shell.state.auth.phase, sovra_core::AuthPhase::WaitingForGoogle { .. });
                                    shell.advanced_signin_open = false;
                                    shell.advanced_signin_return_workspace = false;
                                    shell.login_create_account = false;
                                    shell.login_add_password = false;
                                    if let Some((passphrase, unlock_mode)) =
                                        shell.pending_setup_encryption.take()
                                    {
                                        shell.login_encrypt_enabled = false;
                                        shell.vault_enabling_from_setup = true;
                                        let _ = cx.global::<RuntimeClient>().0.send(
                                            Command::Vault(sovra_core::VaultCommand::Enable {
                                                passphrase,
                                                unlock_mode,
                                                auto_lock:
                                                    sovra_core::vault::AutoLockDuration::Off,
                                            }),
                                        );
                                    }
                                }
                                sovra_core::AuthEvent::SignedOut => {
                                    return_from_google = false;
                                    shell.advanced_signin_open = false;
                                    shell.advanced_signin_return_workspace = false;
                                    shell.workspace_loaded = false;
                                    shell.login_add_password = false;
                                    shell.pending_setup_encryption = None;
                                    shell.vault_enabling_from_setup = false;
                                    // Also when the account in use was removed.
                                    shell.forget_workflows(cx);
                                }
                                sovra_core::AuthEvent::Failed { field, .. } => {
                                    shell.pending_setup_encryption = None;
                                    shell.pending_focus_auth_field = Some(*field);
                                }
                                _ => {}
                            }
                            let form_visible = shell.state.route == ScreenRoute::Login && shell.advanced_signin_open;
                            shell.advanced_signin.update(cx, |view, cx| view.observed(auth_event, form_visible, cx));
                            if let sovra_core::AuthEvent::AdvancedSignInProgress(sovra_core::advanced_signin::SignInProgress::Browser { url }) = auth_event {
                                cx.open_url(url);
                            }
                        }
                        if let sovra_core::Event::Auth(
                            sovra_core::AuthEvent::GoogleSignInStarted { .. },
                        ) = &event
                        {
                            Self::open_google_page(cx);
                        }
                        if matches!(&event, sovra_core::Event::Code(_)) {
                            // With no reader holding the conversation, the
                            // change below is made in place, not on a copy.
                            shell
                                .code_view
                                .update(cx, |view, _| view.release_transcript());
                            // When an agent began waiting or finished is told by
                            // this computer's clock.
                            shell.state.code.clock = crate::notifications_view::now();
                        }
                        if let sovra_core::Event::Projects(event) = &event {
                            shell.artifacts_view.update(cx, |view,cx| view.project_event(event,cx));
                            // A confirmation belongs to one take. Timer ticks keep it
                            // armed, but stopping or starting a take must clear it.
                            if let sovra_core::projects::ProjectEvent::Recording(status) = event
                                && !matches!(status.phase, sovra_core::projects::RecordingPhase::Running(_))
                                && PendingDelete::is(cx, PendingDelete::RECORDING)
                            {
                                shell.forget_pending_delete(cx);
                            }
                            shell.projects_view.update(cx, |view, cx| {view.meeting_event(event, cx); view.reader_event(event, cx); view.follow_chat(event, cx);});
                        }
                        // Sovra locked by itself. Nothing can be saved any more, and each
                        // chat is as it was at the last step of its reply.
                        if matches!(event, sovra_core::Event::Vault(sovra_core::VaultEvent::Locked)) {
                            for session_id in shell.state.interrupt_every_reply() {
                                let _ = cx
                                    .global::<RuntimeClient>()
                                    .0
                                    .send(Command::InterruptSession { session_id });
                            }
                        }
                        let was_login = shell.state.route == ScreenRoute::Login;
                        if let Some(command) = shell.state.apply_event(&event) {
                            threads_to_persist.insert(
                                event
                                    .session_id()
                                    .unwrap_or(&shell.state.session_id)
                                    .to_owned(),
                            );
                            let _ = cx.global::<RuntimeClient>().0.send(command);
                            shell.report_started_schedule_runs(cx);
                        }
                        if matches!(&event, sovra_core::Event::ChatHistoryLoaded { .. }) {
                            shell.hello.begin(shell.state.threads.len());
                        }
                        // After the fold above, which kept the plan's card in
                        // its chat true: that chat is saved with it.
                        if let sovra_core::Event::WorkflowPlan(event) = &event {
                            threads_to_persist.insert(event.session_id.clone());
                            shell.workflow_plan_event(event, cx);
                        }
                        // After the fold above: the page and the pane read the
                        // desk's state with this event already in it.
                        if let sovra_core::Event::WorkflowDesk(event) = &event {
                            shell.workflow_desk_event(event, cx);
                        }
                        shell.app_uses_follow(&event, cx);
                        if let sovra_core::Event::Workflow(event) = &event {
                            shell.workflow_run_event(event, cx);
                        }
                        if !was_login && shell.state.route == ScreenRoute::Login {
                            shell.pending_focus_login = true;
                        }
                        if let sovra_core::Event::Vault(vault_event) = &event
                            && matches!(
                                vault_event,
                                sovra_core::VaultEvent::RecoveryKeyReady { .. }
                                    | sovra_core::VaultEvent::Failed { .. }
                            )
                        {
                            let setup_failed = shell.vault_enabling_from_setup
                                && matches!(vault_event, sovra_core::VaultEvent::Failed { .. });
                            shell.vault_enabling_from_setup = false;
                            if setup_failed {
                                shell.maybe_load_workspace_data(cx);
                                shell.open_security_settings(None, cx);
                            }
                        }
                        if matches!(&event, sovra_core::Event::Auth(_) | sovra_core::Event::Vault(_))
                            && !shell.vault_enabling_from_setup
                        {
                            shell.maybe_load_workspace_data(cx);
                        }
                        if matches!(&event, sovra_core::Event::Auth(_)) {
                            shell.models.update(cx, |models, cx| {
                                models.google.sign_in_email.clone_from(&shell.state.google.sign_in_email);
                                cx.notify();
                            });
                        }
                        if matches!(&event, sovra_core::Event::Auth(_) | sovra_core::Event::Vault(_))
                            && shell.state.route != ScreenRoute::MainWorkspace
                        {
                            shell.close_plugin_workspace();
                        }
                        if let sovra_core::Event::ProjectPrepared(response) = &event {
                            shell.project_prepared(response, cx);
                        }
                        if let sovra_core::Event::Code(event) = &event {
                            let in_front = shell.state.active_tab == NavTab::Code;
                            shell.code_view.update(cx, |view, cx| {
                                view.observed(event, &shell.state.code, in_front, cx);
                            });
                        }
                        if matches!(&event, sovra_core::Event::Models(_)) {
                            shell.code_view.update(cx, crate::code_view::CodeView::models_changed);
                        }
                        // After the address book is the new one. A message that was
                        // written on People waits in the chat to be read once more.
                        if let sovra_core::Event::Connections(event) = &event
                            && shell.people_heard(event, cx)
                        {
                            shell.chat.follow_latest();
                            shell.select_tab(NavTab::Chat, cx);
                        }
                        if let Some(session_id) = completed_session
                            && let Some((sid, prompt, reply)) =
                                shell.state.take_pending_title_request(&session_id)
                        {
                            let _ =
                                cx.global::<RuntimeClient>()
                                    .0
                                    .send(Command::GenerateChatTitle {
                                        session_id: sid,
                                        prompt,
                                        reply,
                                    });
                        }
                        // The Groups tab renders this computer's group and its
                        // knowledge. Last, and by value: a group event carries
                        // every shared note and the whole roster, and every
                        // reader above only borrowed it.
                        if let sovra_core::Event::Group(event) = event {
                            if let sovra_core::group::GroupEvent::Memberships(groups) = &*event {
                                threads_to_persist.extend(shell.take_my_groups(groups));
                            }
                            let (can_answer, unread) = shell.models.update(cx, |models, cx| {
                                models.apply_group_event(*event, cx);
                                let can_answer = models
                                    .groups
                                    .memberships
                                    .iter()
                                    .any(|m| m.can_borrow_ai)
                                    || (models.groups.group.is_some()
                                        && models.groups.work.use_group);
                                let unread: usize =
                                    models.groups.memberships.iter().map(|m| m.new).sum();
                                (can_answer, unread)
                            });
                            shell.state.group_can_answer = can_answer;
                            shell.state.group_unread = unread;
                            let groups = shell.models.read(cx).groups.groups_to_share_with();
                            shell.chat.share.set_groups(groups);
                        }
                    }
                    // A line about a workflow is kept in the chat its name was sent
                    // in, and news of its run is asked for once.
                    threads_to_persist.extend(shell.state.take_chats_with_workflow_news());
                    let runs = shell.state.take_runs_to_follow();
                    if !runs.is_empty() {
                        let _ = cx
                            .global::<RuntimeClient>()
                            .0
                            .send(Command::FollowWorkflowRuns { runs });
                    }
                    if !threads_to_persist.is_empty() {
                        changed = Redraw::Everything;
                    }
                    for session in steps_to_persist.difference(&threads_to_persist) {
                        shell.persist(session, cx, |thread| Command::SaveChatStep { thread });
                    }
                    for session in threads_to_persist {
                        shell.persist_thread(&session, cx);
                    }
                    if prefetch_media {
                        shell.prefetch_inline_media_images(cx);
                    }
                    match changed {
                        Redraw::Nothing => {}
                        // About a hundred of these arrive a second while a reply
                        // is written: the conversation is redrawn, the cached
                        // sidebar and workflow pane beside it are not built again.
                        Redraw::Conversation => {
                            shell.refresh_transcript(cx);
                            // A pane over the chat has the last words of it.
                            if shell.side.covers_chat()
                                && shell.workflow_pane.read(cx).repeats_the_chat()
                            {
                                let pane = shell.workflow_pane.entity_id();
                                design::redraw_with_spinners(pane, cx);
                            }
                        }
                        Redraw::Everything => shell.refresh(cx),
                    }
                });
                if applied.is_err() {
                    break; // view dropped
                }
                for event in &presence {
                    cx.update(|cx| crate::window_host::observe(event, cx));
                }
                // Read for every batch: the shell can be shown in a later window, or
                // in none.
                let Ok(shown_in) = this.read_with(cx, |shell, _| shell.window) else {
                    break;
                };
                let in_front = shown_in
                    .update(cx, |_, window, _| window.is_window_active())
                    .unwrap_or(false);
                if !in_front {
                    cx.update(|cx| {
                        for alert in &alerts {
                            crate::system_notices::news(alert, cx);
                        }
                    });
                }
                // The result of adding a plugin, told wherever the person is.
                if let Ok(Some(toast)) = this.update(cx, |shell, _| shell.plugins.toast.take()) {
                    let shell = this.clone();
                    let _ = shown_in.update(cx, |_, window, cx| {
                        crate::plugin_browser::show_toast(shell, toast, window, cx);
                    });
                }
                if clear_login_password {
                    let cleared = shown_in.update(cx, |_, window, cx| {
                        if return_from_google {
                            window.activate_window();
                        }
                        if let Some(shell) = this.upgrade() {
                            shell.update(cx, |shell, cx| {
                                shell.clear_login_secrets(window, cx);
                            });
                        }
                    });
                    if cleared.is_err() {
                        // Only a window can change a text box: the next one does,
                        // before it is drawn.
                        let _ = this.update(cx, |shell, _| shell.forget_password = true);
                    }
                }
                if clear_unlock_inputs {
                    let cleared = shown_in.update(cx, |_, window, cx| {
                        if let Some(shell) = this.upgrade() {
                            shell.update(cx, |shell, cx| {
                                shell.unlock.clear_inputs(window, cx);
                            });
                        }
                    });
                    if cleared.is_err() {
                        let _ = this.update(cx, |shell, _| shell.unlock.pending_clear = true);
                    }
                }
                if quit_to_install {
                    // Close the normal way so chats and settings are saved; the
                    // installer is waiting for this process to end. The person was
                    // asked before the installer started.
                    tracing::info!("closing so the update can install");
                    cx.update(crate::window_host::begin_quit);
                }
                for event in remote_requests {
                    let sovra_core::remote_control::RemoteEvent::UiRequest {
                        generation,
                        phone,
                        session,
                        request_id,
                        revision,
                        request,
                        deadline,
                    } = event
                    else {
                        continue;
                    };
                    let output = shown_in.update(cx, |_, window, cx| {
                        let allowed = this.upgrade().is_some_and(|shell| {
                            let shell = shell.read(cx);
                            shell
                                .state
                                .remote_control
                                .accepts(generation, phone, session)
                                && shell.models.read(cx).remote_revoked_generation
                                    != Some(generation)
                                && shell.models.read(cx).remote_forgotten_phone != Some(phone)
                                && shell
                                    .models
                                    .read(cx)
                                    .remote_control
                                    .accepts(generation, phone, session)
                        });
                        if allowed && deadline > std::time::Instant::now() {
                            crate::remote_control_view::execute(
                                request,
                                &format!("{}:{}", generation.to_hex(), session.to_hex()),
                                revision.as_deref(),
                                this.upgrade(),
                                gpui_kit::Bounds::new(
                                    gpui_kit::Point::default(),
                                    window.viewport_size(),
                                ),
                                window,
                                cx,
                            )
                        } else {
                            Err(crate::remote_control_view::failure(
                                sovra_core::remote_control::ErrorCode::Disabled,
                                "Phone access was revoked or the request expired.",
                            ))
                        }
                    });
                    let result = match output {
                        Ok(Ok(output)) => cx
                            .background_executor()
                            .spawn(async move { output.encode() })
                            .await
                            .map_err(|error| {
                                crate::remote_control_view::failure(
                                    sovra_core::remote_control::ErrorCode::OutcomeUnknown,
                                    &error,
                                )
                            }),
                        Ok(Err(error)) => Err(error),
                        Err(_) => Err(crate::remote_control_view::window_closed()),
                    };
                    let _ = this.update(cx, |_, cx| {
                        let _ = cx.global::<RuntimeClient>().0.send(Command::RemoteControl(
                            sovra_core::remote_control::RemoteCommand::UiReply {
                                generation,
                                request_id,
                                result,
                            },
                        ));
                    });
                }
                for (generation, request_id, request, deadline) in development_requests {
                    let output = shown_in.update(cx, |_, window, cx| {
                        let allowed = this.upgrade().is_some_and(|shell| {
                            let shell = shell.read(cx);
                            shell.state.development.accepts(&generation)
                                && shell.models.read(cx).development.accepts(&generation)
                        });
                        if allowed && deadline > std::time::Instant::now() {
                            let workspace = this.upgrade().and_then(|shell| shell.read(cx).development_workspace());
                            crate::development_view::execute_with_workspace(
                                request, &generation, workspace,
                                gpui_kit::Bounds::new(gpui_kit::Point::default(), window.viewport_size()), window, cx,
                            )
                        } else {
                            Err("Development access was revoked or the request expired.".into())
                        }
                    });
                    let result = match output {
                        Ok(Ok(output)) => {
                            cx.background_executor()
                                .spawn(async move { output.encode() })
                                .await
                        }
                        Ok(Err(error)) => Err(error),
                        Err(_) => Err("Sovra's window is closed. Open Sovra again (run `sovra --show`) to inspect or use its screen.".into()),
                    };
                    let _ = this.update(cx, |_, cx| {
                        let _ = cx.global::<RuntimeClient>().0.send(Command::Development(
                            sovra_core::development::DevelopmentCommand::UiReply {
                                generation,
                                request_id,
                                result,
                            },
                        ));
                    });
                }
            }
        });
        let shell_handle = cx.entity().downgrade();
        models.update(cx, |models, cx| {
            models.security_settings.update(cx, |view, _| {
                view.set_shell(shell_handle.clone());
            });
        });
        // The sidebar is a cached view: it is built again only when told to.
        // Anything that says the shell or the Models page changed tells it;
        // the one thing that does not is a batch of streamed words, which
        // redraws the conversation alone (the event loop below).
        let sidebar = cx.new(|_| crate::sidebar::Sidebar::new(shell_handle.clone()));
        let sidebar_changes = [
            cx.observe_self({
                let sidebar = sidebar.clone();
                move |_, cx| sidebar.update(cx, |_, cx| cx.notify())
            }),
            cx.observe(&models, {
                let sidebar = sidebar.clone();
                move |_, _, cx| sidebar.update(cx, |_, cx| cx.notify())
            }),
        ];
        let team_view = {
            let shell = shell_handle.clone();
            cx.new(|cx| crate::team_view::TeamView::new(shell, window, cx))
        };
        let artifacts_view = {
            let shell = shell_handle.clone();
            cx.new(|cx| crate::artifacts_view::ArtifactsView::new(shell, window, cx))
        };
        let projects_view = {
            let shell = shell_handle.clone();
            cx.new(|cx| crate::projects_view::ProjectsView::new(shell, window, cx))
        };
        let workflow_pane = {
            let shell = shell_handle.clone();
            cx.new(|cx| {
                crate::workflow_panel::pane::WorkflowPane::new(shell, session_namespace, window, cx)
            })
        };
        let chat = ChatPresentation::new(window, cx);
        let workflow_questions = {
            let shell = shell_handle.clone();
            let chat = chat.list.clone();
            cx.new(|cx| crate::workflow_panel::questions::Questions::new(shell, chat, cx))
        };
        // Like the sidebar, the pane is built when it is told of a change. It says how the
        // chat, the workflow and its runs stand, which AI answers here, and what is asked.
        let workflow_pane_changes = [
            cx.observe_self({
                let pane = workflow_pane.clone();
                move |_, cx| pane.update(cx, |_, cx| cx.notify())
            }),
            cx.observe(&models, {
                let pane = workflow_pane.clone();
                move |_, _, cx| pane.update(cx, |_, cx| cx.notify())
            }),
            cx.observe(&workflow_questions, {
                let pane = workflow_pane.clone();
                move |_, _, cx| pane.update(cx, |_, cx| cx.notify())
            }),
        ];
        let decisions_view = {
            let shell = shell_handle.clone();
            cx.new(|cx| crate::decisions_view::DecisionsView::new(shell, window, cx))
        };
        let records_view = {
            let shell = shell_handle.clone();
            cx.new(|cx| crate::records_view::RecordsView::new(shell, window, cx))
        };
        let google_card = {
            let shell = shell_handle.clone();
            cx.new(|cx| crate::google_card::GoogleCard::new(shell, window, cx))
        };
        models.update(cx, |models, _| {
            models.google_card = Some(google_card.clone());
        });
        let github_card = {
            let shell = shell_handle.clone();
            cx.new(|cx| crate::github_card::GitHubCard::new(shell, window, cx))
        };
        models.update(cx, |models, _| {
            models.github_card = Some(github_card.clone());
        });
        let microsoft_card = {
            let shell = cx.entity().downgrade();
            let scroll = models.read(cx).connections_scroll.clone();
            cx.new(|cx| crate::microsoft_card::MicrosoftCard::new(shell, scroll, window, cx))
        };
        models.update(cx, |models, _| {
            models.microsoft_card = Some(microsoft_card.clone());
        });
        let notebooklm_card = {
            let shell = shell_handle.clone();
            cx.new(|cx| crate::notebooklm_card::NotebookLmCard::new(shell, window, cx))
        };
        models.update(cx, |models, _| {
            models.notebooklm_card = Some(notebooklm_card.clone());
        });
        let github_try_asking = cx.subscribe_in(
            &github_card,
            window,
            |shell, _, ask: &crate::google_card::TryAsking, window, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.offer_words(&ask.prompt, window, cx);
            },
        );
        let notebooklm_try_asking = cx.subscribe_in(
            &notebooklm_card,
            window,
            |shell, _, ask: &crate::google_card::TryAsking, window, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.offer_words(&ask.prompt, window, cx);
            },
        );
        let try_asking = cx.subscribe_in(
            &google_card,
            window,
            |shell, _, ask: &crate::google_card::TryAsking, window, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.offer_words(&ask.prompt, window, cx);
            },
        );
        let team_ask = cx.subscribe_in(
            &team_view,
            window,
            |shell, _, ask: &crate::team_view::AskTeam, window, cx| {
                shell.ask_team(ask, window, cx);
            },
        );
        Self {
            state: WorkspaceState::new_at(session_namespace, wall_time()),
            file_picker: None,
            next_attachment_id: 0,
            chat,
            preparation: crate::project_prep::PreparationView::default(),
            _composer_events: composer_events,
            _history_search_events: history_search_events,
            _models_events: models_events,
            _models_navigation: models_navigation,
            _pi_navigation: pi_navigation,
            _share_sheet_request: share_sheet_request,
            _models_tour: models_tour,
            _connection_navigation: connection_navigation,
            _show_local_ai: show_local_ai,
            _show_models: show_models,
            _open_groups: open_groups,
            _open_workflow: open_workflow,
            _install_phone: install_phone,
            focus_handle,
            keyboard,
            history_compact: Self::sidebar_rail(window),
            history_overlay_open: false,
            side: crate::side_pane::SideSlot::new(design::WidthClass::of_window(window), cx),
            nav_keys: crate::sidebar::NavKeyboard::new(cx),
            drawer_keys: crate::sidebar::NavKeyboard::new(cx),
            short_window: design::is_short_window(window),
            box_lines: crate::composer::MOST_LINES,
            hello: crate::welcome::Hello::default(),
            _hello_wait: cx.spawn(async move |shell, cx| {
                cx.background_executor()
                    .timer(crate::welcome::FIRST_WORDS_WAIT)
                    .await;
                let _ = shell.update(cx, Self::stop_waiting_for_first_words);
            }),
            window_rems: design::window_room(window),
            composer_input,
            composer_area: cx.focus_handle(),
            before_message_box: false,
            text_drafts: std::collections::HashMap::new(),
            left_for_a_task: None,
            pending_composer_text: None,
            phone_words: crate::phone_words::PhoneWords::default(),
            not_typed: std::collections::HashMap::new(),
            message_waits: None,
            taken: None,
            draft_stays: None,
            delete_confirm_timer: None,
            _rename_events: rename_events,
            started_chat_drafts: std::collections::HashSet::new(),
            writing: false,
            skills: sovra_core::skills::SkillCatalog::default(),
            skill_menu: crate::skill_menu::MenuState::default(),
            phone_install: crate::phone_install_view::PhoneInstallUi::default(),
            pending_helper_setup: None,
            skill_library,
            plugins,
            screen: crate::screen_pane::ScreenPane::default(),
            workflows: crate::workflows_view::WorkflowsPage::new(window, cx),
            workflow_pane,
            workflow_apps: std::rc::Rc::default(),
            app_uses: crate::workflow_panel::used_by::AppUses::default(),
            workflow_questions,
            share_sheet: crate::group_share_sheet::GroupShareSheet::new(window, cx),
            media_lightbox: None,
            media_playback: sovra_core::media_playback::MediaPlaybackState::Idle,
            media_preview_cache: std::collections::HashMap::new(),
            media_inline_requests: std::collections::HashMap::new(),
            media_inline_images: std::collections::HashMap::new(),
            media_preview_seq: 0,
            voice: crate::voice_view::VoiceUi::default(),
            notifications_ui: crate::notifications_view::NotificationsUi::new(cx),
            knowledge_map: crate::knowledge_map::MapView::new(window, cx),
            explorer,
            file_index,
            memory_view,
            history_search_input,
            rename_thread_input,
            schedule_name_input,
            schedule_cadence_input,
            schedule_prompt_input,
            schedule_form_open: false,
            schedule_pending: None,
            schedule_error: None,
            schedule_reset_on_open: false,
            schedule_scroll: gpui_kit::ScrollHandle::new(),
            schedule_rows: crate::near_rows::NearRows::default(),
            schedule_timeline_range: TimelineRange::Hours24,
            advanced_signin,
            advanced_signin_open: false,
            advanced_signin_return_workspace: false,
            unlock,
            workspace_loaded: false,
            chats_put_away: false,
            login_name_input,
            login_create_account: false,
            login_add_password: false,
            login_email_input,
            login_password_input,
            login_confirm_password_input,
            login_encrypt_enabled: false,
            login_encrypt_unlock_mode: sovra_core::vault::UnlockMode::PassphraseEveryLaunch,
            login_encrypt_passphrase_input,
            login_encrypt_confirm_input,
            pending_setup_encryption: None,
            vault_enabling_from_setup: false,
            pending_focus_auth_field: None,
            pending_focus_login: false,
            _login_input_events: login_input_events,
            knowledge_times_open: false,
            knowledge: crate::knowledge_view::KnowledgePage::new(cx),
            pattern_place: crate::knowledge_view::PatternPlace::default(),
            pattern_offer: None,
            pattern_added: None,
            knowledge_vocabulary_open: false,
            knowledge_scroll: gpui_kit::ScrollHandle::new(),
            people_selected: None,
            people_search_input,
            people_shown: sovra_core::PEOPLE_PAGE,
            people_groups_shown: sovra_core::PEOPLE_PAGE,
            people_revision: 0,
            announced_open_chat: None,
            phone_navigation: crate::remote_control_view::PhoneNavigation::default(),
            people_page: crate::knowledge_view::PeopleListCache::new(cx),
            _people_search_events: people_search_events,
            chat_model_picker: None,
            chat_group_picker: None,
            models,
            code_view: cx
                .new(|cx| crate::code_view::CodeView::new(shell_handle.clone(), window, cx)),
            ai_tiers,
            training_view: cx.new(|cx| crate::training_view::TrainingView::new(window, cx)),
            team_view,
            artifacts_view,
            decisions_view,
            studio: studio::Studio::default(),
            projects_view,
            not_about: None,
            went_back: None,
            project_drop: None,
            records_view,
            saved_page: SavedPage::Work,
            _team_ask: team_ask,
            _try_asking: try_asking,
            google_card,
            github_card,
            microsoft_card,
            notebooklm_card,
            _github_try_asking: github_try_asking,
            _notebooklm_try_asking: notebooklm_try_asking,
            turn_ticker: None,
            window_title: String::new(),
            window: window.window_handle(),
            forget_password: false,
            open_again: Vec::new(),
            transcript: cx.new(|_| crate::chat_view::Transcript::new(shell_handle)),
            sidebar,
            _sidebar_changes: sidebar_changes,
            _workflow_pane_changes: workflow_pane_changes,
            read_aloud: false,
            _events: task,
        }
    }

    /// Shows this shell in a new window after its earlier one was closed. Call it
    /// while the new window is being built, before the shell is drawn there.
    ///
    /// GPUI keeps some registrations with a window and drops them with it, so each
    /// of them is made again here. Everything else (the open page, drafts, agents)
    /// lives in the shell and needs nothing.
    pub fn reattach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window = window.window_handle();
        // The new window has the app's plain title until it is told.
        self.window_title.clear();
        // Root's Tab bindings need a focus path, as in `new`.
        self.focus_handle.focus(window, cx);
        self.keyboard = crate::keyboard::KeyboardPlace::new(window, cx);
        // The old window went without telling the box it lost the keyboard.
        self.chat.composer_focused = false;
        if std::mem::take(&mut self.forget_password) {
            self.clear_login_secrets(window, cx);
        }
        if self.unlock.pending_clear {
            self.unlock.clear_inputs(window, cx);
        }
        crate::window_bound::rebind(window, cx);
        self.code_view
            .update(cx, |view, cx| view.attached(window, cx));
        self.ai_tiers
            .update(cx, |view, cx| view.attached(window, cx));
        for page in std::mem::take(&mut self.open_again) {
            match page {
                WebPage::Plugin(id) => self.reopen_plugin_workspace(id, cx),
                WebPage::Screen(id) => self.reopen_screen(id, cx),
            }
        }
    }

    /// What takes the keyboard when no smaller area can.
    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    /// The window is about to go and this shell stays. Everything that lives inside
    /// that window, or makes no sense without one, ends here. May run twice.
    pub(crate) fn window_closing(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.take_plugin_workspace(cx) {
            self.open_again.push(WebPage::Plugin(id));
        }
        if let Some(id) = self.take_screen(cx) {
            self.open_again.push(WebPage::Screen(id));
        }
        self.code_view
            .update(cx, |view, cx| view.window_closing(cx));
        self.notifications_ui.open = false;
        self.history_overlay_open = false;
        // Nobody can see that the microphone is on, or stop a voice, without a window.
        if self.voice.state.activity != sovra_core::voice::VoiceActivity::Idle
            || self.voice.pending.is_some()
            || self.voice.awaiting_playback
        {
            self.voice_command(sovra_core::voice::VoiceCommand::Stop, cx);
        }
    }

    /// State changed: redraw the shell and the cached conversation view.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.state.file_setup = self
            .state
            .file_drafts
            .get(&self.state.session_id)
            .and_then(sovra_core::files::AttachmentDraft::ready)
            .filter(|files| !files.is_empty())
            .and_then(|files| self.models.read(cx).state.model_for_files(&files).err());
        self.refresh_transcript(cx);
        // Team and Artifacts read the roster and library from this state.
        match self.state.active_tab {
            NavTab::Code => self.code_view.update(cx, |_, cx| cx.notify()),
            NavTab::Team => self.team_view.update(cx, |_, cx| cx.notify()),
            // Its own buttons lead here, while it is already being updated.
            NavTab::Projects => App::notify(cx, self.projects_view.entity_id()),
            NavTab::Artifacts => {
                self.artifacts_view.update(cx, |_, cx| cx.notify());
                self.decisions_view.update(cx, |_, cx| cx.notify());
                self.records_view.update(cx, |_, cx| cx.notify());
            }
            NavTab::Knowledge => self.memory_view.update(cx, |_, cx| cx.notify()),
            NavTab::Settings | NavTab::Connections => {
                self.google_card.update(cx, |_, cx| cx.notify());
                self.github_card.update(cx, |_, cx| cx.notify());
                self.microsoft_card.update(cx, |_, cx| cx.notify());
                self.notebooklm_card.update(cx, |_, cx| cx.notify());
            }
            NavTab::Chat
            | NavTab::Models
            | NavTab::Schedules
            | NavTab::Skills
            | NavTab::Plugins
            | NavTab::Groups
            | NavTab::Training
            | NavTab::Workflows => {}
        }
        cx.notify();
    }

    /// The docked sidebar's content, built for its cached view
    /// ([`crate::sidebar::Sidebar`]).
    pub(crate) fn render_docked_sidebar(
        &mut self,
        short: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let connections_summary = self.models.read(cx).connection_nav_summary();
        render_sidebar(
            &self.state,
            &self.skills,
            connections_summary.as_deref(),
            &crate::sidebar::HistoryInputs {
                search: &self.history_search_input,
                rename: &self.rename_thread_input,
            },
            SidebarChrome::from_flags(self.history_compact || self.state.history_collapsed, short),
            &self.nav_keys,
            cx,
        )
        .into_any_element()
    }

    /// Only the conversation changed (a parse landed, a timer ticked, it scrolled).
    pub(crate) fn refresh_transcript(&self, cx: &mut Context<Self>) {
        self.transcript.update(cx, |_, cx| cx.notify());
    }

    pub fn status(&self) -> &RuntimeStatus {
        &self.state.runtime_status
    }

    pub(crate) fn code_model_choices(&self, cx: &App) -> Vec<sovra_core::code::CodeModelChoice> {
        sovra_core::code::code_model_choices(&self.models.read(cx).state)
    }

    /// The connections and their models, for naming the model an agent runs on.
    pub(crate) fn models_state<'a>(&self, cx: &'a App) -> &'a sovra_core::models::ModelsState {
        &self.models.read(cx).state
    }

    /// Has an AI on this computer loaded while the person writes. It takes seconds
    /// to read one from disk, and they would otherwise wait for it after sending.
    fn get_local_ai_ready(&self, cx: &App) {
        let models = self.models_state(cx);
        let local = models.preferences.active.as_ref().is_some_and(|active| {
            models.connections.iter().any(|connection| {
                connection.id == active.connection_id
                    && connection.kind == sovra_core::models::ProviderKind::Ollama
            })
        });
        if local
            && let Err(error) = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::Models(sovra_core::models::ModelCommand::GetReady))
        {
            tracing::debug!(%error, "the AI on this computer was not loaded in advance");
        }
    }

    pub fn workspace(&self) -> &WorkspaceState {
        &self.state
    }

    /// This computer's group, as the Groups tab folds it from `Event::Group`.
    /// Artifacts and Knowledge read it to offer "Share with my group".
    pub(crate) fn groups<'a>(&self, cx: &'a App) -> &'a sovra_core::group::GroupsView {
        &self.models.read(cx).groups
    }

    /// Chat composer placeholder currently held by the input (follows UI language).
    #[must_use]
    pub fn composer_placeholder(&self, cx: &App) -> String {
        self.composer_input
            .read(cx)
            .presentation()
            .placeholder()
            .to_string()
    }

    /// Login password placeholder currently held by the input (follows UI language).
    #[must_use]
    pub fn login_password_placeholder(&self, cx: &App) -> String {
        self.login_password_input
            .read(cx)
            .presentation()
            .placeholder()
            .to_string()
    }

    /// The People page's "Find someone" box.
    pub fn people_search(&self) -> &Entity<InputState> {
        &self.people_search_input
    }

    /// Puts the keyboard on the window as a whole, so Tab starts from the first
    /// control of the page in front.
    pub(crate) fn focus_shell(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx);
    }

    /// Opens Code with a fresh project for a board (a `code::DEVICE_MODELS` id) at
    /// `address` (`user@address` for a board reached over SSH), the click behind
    /// **Start developing**.
    pub fn code_for_board(
        &mut self,
        model: &str,
        address: Option<String>,
        exact: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.code_view.update(cx, |view, cx| {
            view.start_board_project(model, address, exact, cx);
        });
        self.select_tab(NavTab::Code, cx);
    }

    /// Puts words that belong to the open Code project (`/goal pause`) in its box,
    /// ready to send there. New work goes through [`Self::route_to_code`] instead.
    pub(crate) fn continue_in_code(&mut self, prompt: String, cx: &mut Context<Self>) {
        // The words of a shortcut typed in chat are still in its box here.
        let by_phone = self.free_for_a_phone(cx);
        self.code_view
            .update(cx, |view, cx| view.prefill(prompt, by_phone, cx));
        self.select_tab(NavTab::Code, cx);
    }

    /// Takes new work from chat (a request to build or change something, a `/goal`
    /// with an objective) to Code's Start page, which first asks where to save it.
    /// Code sends it to the helper as soon as the person chooses the project's
    /// folder, and never to a project that merely happened to be open.
    pub(crate) fn route_to_code(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.code_view
            .update(cx, |view, cx| view.carry_request(prompt, cx));
        self.select_tab(NavTab::Code, cx);
    }

    /// New work chat understood (see [`sovra_core::code::entry`]): Code's Start page
    /// asks where to save it, and a board the chat named comes along with the Pi's
    /// real address when this chat is about a paired Pi.
    pub(crate) fn route_project(
        &mut self,
        project: sovra_core::code::entry::NewProject,
        chat_pi: Option<&ChatPiReference>,
        cx: &mut Context<Self>,
    ) {
        let device = project.device.map(|model| {
            let paired = self.paired_pis(cx);
            let bound = chat_pi
                .and_then(|reference| reference.service_id.as_ref())
                .and_then(|service_id| {
                    paired
                        .iter()
                        .find(|(id, _)| id == service_id)
                        .map(|(_, setup)| setup.clone())
                });
            let setups: Vec<_> = if chat_pi.is_none() {
                paired.into_iter().map(|(_, setup)| setup).collect()
            } else {
                Vec::new()
            };
            sovra_core::code::entry::device_target(model, bound.as_ref(), &setups)
        });
        self.code_view
            .update(cx, |view, cx| view.carry_project(project, device, cx));
        self.select_tab(NavTab::Code, cx);
    }

    /// **Build a project** on a Pi chat card: Code's Start page for a project on that
    /// board, carrying whatever is typed in the chat box as what to make.
    pub(crate) fn build_on_chat_pi(
        &mut self,
        service_id: &str,
        board_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pico = sovra_core::raspberry_pi::board(board_id)
            .is_some_and(|board| board.family == sovra_core::raspberry_pi::Family::Pico);
        let model = sovra_core::code::device_model(if pico {
            "raspberry-pi-pico"
        } else {
            "raspberry-pi"
        });
        let typed = self.composer_input.read(cx).value().trim().to_owned();
        // A shortcut being typed is not a description of the project.
        let shortcut_or_empty = typed.is_empty() || typed.starts_with('/');
        let request = (!shortcut_or_empty)
            .then(|| self.state.words_for_code(&typed, self.the_box_is_typed(cx)))
            .flatten();
        // What can be a group's stays in the box.
        let left_out = !shortcut_or_empty && request.is_none();
        if request.is_some() {
            self.clear_composer(window, cx);
        }
        let chat_pi = ChatPiReference {
            service_id: Some(service_id.to_owned()),
        };
        self.route_project(
            sovra_core::code::entry::NewProject {
                left_out,
                ..sovra_core::code::entry::NewProject::new(request, model)
            },
            Some(&chat_pi),
            cx,
        );
    }

    /// The recent Pi this chat is about. A text-only board mention without a card
    /// leaves its paired service unclear, so do not bind to a different device.
    pub(crate) fn chat_pi_reference(&self) -> Option<ChatPiReference> {
        let skip = self
            .state
            .messages
            .len()
            .saturating_sub(sovra_core::code::entry::EARLIER_MESSAGES);
        self.state.messages[skip..]
            .iter()
            .rev()
            .find_map(|message| {
                if let Some(service_id) =
                    message
                        .widgets
                        .iter()
                        .rev()
                        .find_map(|widget| match widget {
                            sovra_core::AgUiWidget::RaspberryPi { service_id, .. } => {
                                Some(service_id.clone())
                            }
                            _ => None,
                        })
                {
                    return Some(ChatPiReference {
                        service_id: Some(service_id),
                    });
                }
                let text = message.text.to_lowercase();
                sovra_core::code::entry::device_named(&text)
                    .map(|_| ChatPiReference { service_id: None })
            })
    }

    /// Every paired Pi, by its service id.
    fn paired_pis(&self, cx: &App) -> Vec<(String, sovra_core::raspberry_pi::PiSetup)> {
        self.models
            .read(cx)
            .services
            .services
            .iter()
            .filter_map(|service| {
                sovra_core::raspberry_pi::service_setup(service)
                    .map(|setup| (service.id.clone(), setup))
            })
            .collect()
    }

    /// `/code` on its own: Code's Start page, to choose the project's folder.
    pub(crate) fn open_empty_code(&mut self, cx: &mut Context<Self>) {
        self.code_view
            .update(cx, crate::code_view::CodeView::start_empty);
        self.select_tab(NavTab::Code, cx);
    }

    /// The model in the status bar opens where that model is chosen: a Code
    /// project's own model under More, otherwise the Models page.
    pub(crate) fn choose_status_model(&mut self, cx: &mut Context<Self>) {
        if self.code_project_model(cx).is_some() {
            self.code_view
                .update(cx, crate::code_view::CodeView::show_model_choice);
            return;
        }
        self.select_tab(NavTab::Models, cx);
        self.models
            .update(cx, crate::models_view::ModelsView::open_model_catalog);
    }

    /// Opens one artifact in the Artifacts page (from a chat card).
    pub fn open_artifact(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.state.artifacts.artifacts.iter().any(|artifact| {
            artifact.id == id && artifact.kind == sovra_core::artifacts::ArtifactKind::Screen
        }) {
            self.open_screen(id, cx);
            return;
        }
        self.saved_page = SavedPage::Work;
        self.select_tab(NavTab::Artifacts, cx);
        self.artifacts_view.update(cx, |view, cx| view.show(id, cx));
    }

    pub(crate) fn open_decisions(&mut self, cx: &mut Context<Self>) {
        self.saved_page = SavedPage::Decisions;
        self.select_tab(NavTab::Artifacts, cx);
        self.decisions_view
            .update(cx, crate::decisions_view::DecisionsView::show);
    }

    /// Opens the other company records on one of their pages.
    pub(crate) fn open_records(
        &mut self,
        page: sovra_core::records::RecordPage,
        cx: &mut Context<Self>,
    ) {
        self.saved_page = SavedPage::Records;
        self.select_tab(NavTab::Artifacts, cx);
        self.records_view.update(cx, |view, cx| view.show(page, cx));
    }

    pub(crate) fn record_decision(
        &mut self,
        draft: sovra_core::decisions::DecisionDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.saved_page = SavedPage::Decisions;
        self.select_tab(NavTab::Artifacts, cx);
        self.decisions_view
            .update(cx, |view, cx| view.start(draft, window, cx));
    }

    /// Opens a separate chat for one helper, a chosen group, or every helper.
    /// "Ask Priya" only pre-fills `@priya` and leaves the room alone.
    pub(crate) fn ask_team(
        &mut self,
        ask: &crate::team_view::AskTeam,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.showing_chat() && self.state.chat_project().is_some() {
            self.choose_project_helpers(ask, window, cx);
            return;
        }
        self.open_regular_chat(window, cx);
        if let Some(room) = &ask.room {
            self.take_the_box_to(room.clone(), cx);
        } else if let Some(id) = &ask.member {
            // What is typed already is for them, too, unless it is for somebody else.
            let typed = self.draft_in_the_box(cx);
            let takes_along =
                !self.nobody_typed_the_draft(cx) && !typed.trim_start().starts_with(['@', '/']);
            let typed = if takes_along { typed.trim_start() } else { "" };
            self.offer_words(&format!("@{id} {typed}"), window, cx);
        } else {
            // A new helper chat. The conversation already open keeps its transcript.
            self.take_the_box_to(sovra_core::teams::TeamRoom::all_helpers(), cx);
        }
        self.return_to_message_box(window, cx);
        self.refresh(cx);
    }

    pub fn open_memory_source(&mut self, action: sovra_core::MemoryAction, cx: &mut Context<Self>) {
        self.select_tab(NavTab::Knowledge, cx);
        self.open_knowledge(crate::knowledge_view::KnowledgePlace::AboutYou, cx);
        self.memory_view
            .update(cx, |view, cx| view.open_source(action, cx));
    }

    pub(crate) fn navigate_to_tab(
        &mut self,
        tab: NavTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Older phones reselect Chat when the picker hides the message box.
        // Keep the search and its keyboard focus until the person chooses or cancels.
        if tab == NavTab::Chat
            && self.state.active_tab == tab
            && (self.chat_model_picker.is_some() || self.chat_group_picker.is_some())
        {
            self.history_overlay_open = false;
            cx.notify();
            return;
        }
        if self
            .phone_navigation
            .decline_return(tab, self.state.remote_control.session, cx)
        {
            return;
        }
        // Native buttons preserve mouse focus. Release the old page's input so
        // Tab reaches controls on the newly opened page.
        self.focus_handle.focus(window, cx);
        if tab == NavTab::Chat && self.state.chat_project().is_some() {
            self.return_to_regular_chat(window, cx);
            return;
        }
        if tab == NavTab::Projects {
            self.press_projects(window, cx);
        }
        let again = tab == NavTab::Knowledge && self.state.active_tab == tab;
        self.history_overlay_open = false;
        self.select_tab(tab, cx);
        if again {
            self.knowledge_pressed_again(cx);
        }
    }

    /// Opens the unified [`crate::group_share_sheet::GroupShareSheet`] overlay for `item`.
    pub(crate) fn open_share_sheet(
        &mut self,
        item: crate::group_share_sheet::ShareItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::group_share_sheet::ShareItem;
        // The group it is for already. The rest is not known to be for any.
        let its_own = match &item {
            ShareItem::Project { project_id, .. } => (self.state.projects.book.get(project_id))
                .and_then(sovra_core::projects::Project::its_group),
            // What it was written with counts before what the chat uses by now.
            ShareItem::ChatMessage { message_id, .. } => (self.state.messages.iter())
                .position(|message| message.id == *message_id)
                .and_then(|index| self.state.from_group_at(index))
                .map(|from| from.group)
                .or_else(|| self.state.chat_group().map(|group| group.group)),
            ShareItem::Artifact { local_id, .. } => (self.state.artifacts.artifacts.iter())
                .find(|artifact| artifact.id == *local_id)
                .and_then(|artifact| artifact.source.from_group())
                .map(|from| from.group),
            ShareItem::Note { .. } | ShareItem::Template { .. } | ShareItem::File { .. } => None,
        };
        let certain = self.models.read(cx).groups.certain_group(its_own);
        self.share_sheet.open_with(item, certain, window, cx);
    }

    /// Opens the page that sends `group` a one-time copy of a project.
    pub(crate) fn copy_project_to(
        &mut self,
        project: String,
        group: sovra_core::group::GroupId,
        cx: &mut Context<Self>,
    ) {
        self.state.projects.open = Some(project.clone());
        self.select_tab(NavTab::Projects, cx);
        let view = self.projects_view.clone();
        // The page asks this window for the groups, which is busy until the end of this.
        cx.defer(move |cx| {
            view.update(cx, |view, cx| view.copy_for_group(&project, group, cx));
        });
    }

    pub fn select_tab(&mut self, tab: NavTab, cx: &mut Context<Self>) {
        self.chat_model_picker = None;
        self.chat_group_picker = None;
        self.knowledge_map.close();
        self.explorer.reading_personal_source = false;
        self.phone_navigation.changing_tab(
            self.state.active_tab,
            tab,
            self.state.remote_control.session,
            cx,
        );
        self.state.select_tab(tab);
        if tab == NavTab::Code {
            self.code_view.update(cx, crate::code_view::CodeView::load);
        }
        if tab == NavTab::Training {
            let _ = cx.global::<RuntimeClient>().0.send(Command::Training(
                sovra_core::training::TrainingCommand::Load,
            ));
        }
        if tab == NavTab::Knowledge {
            self.knowledge_arrives(cx);
        }
        if tab == NavTab::Workflows {
            self.list_workflows(cx);
        }
        self.models.update(cx, |models, cx| {
            models.remote_only = false;
            models.bug_reports_open = false;
            models.closing_open = false;
            models.security_open = false;
            models.groups_page = tab == NavTab::Groups;
            if tab == NavTab::Connections {
                // Opening the tab shows the catalogue. A setup already in
                // progress keeps going when its key is saved.
                models.connections_page = true;
                models.settings_open = false;
                models.home_open = false;
                models.open_kind = None;
                models.connection_form = None;
                models.form_subscriptions.clear();
                models.manual_form = None;
            } else {
                models.connections_page = false;
                models.open_kind = None;
                models.connection_form = None;
                models.form_subscriptions.clear();
                models.manual_form = None;
                models.setup_flow = false;
                models.settings_open = tab == NavTab::Settings;
                if tab == NavTab::Models {
                    models.open_model_home(cx);
                }
            }
            cx.notify();
        });
        if matches!(tab, NavTab::Models | NavTab::Settings | NavTab::Connections) {
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::Models(sovra_core::models::ModelCommand::Load));
        }
        if tab == NavTab::Connections {
            let _ = cx.global::<RuntimeClient>().0.send(Command::Connections(
                sovra_core::connections::ConnectionCommand::Refresh,
            ));
        }
        self.refresh(cx);
    }

    /// Opens the Connections tab. `keep_editor` leaves a card the caller already
    /// opened; otherwise `kind` opens that card, and `None` shows the catalogue.
    pub(crate) fn present_connections(
        &mut self,
        kind: Option<sovra_core::CatalogueKind>,
        keep_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Move the tab before the models view notifies. The settings observer
        // would otherwise send a closed Settings page back to Models.
        self.state.select_tab(NavTab::Connections);
        self.models.update(cx, |models, cx| {
            models.groups_page = false;
            models.settings_open = false;
            models.home_open = false;
            models.connections_page = true;
            if !keep_editor {
                if let Some(kind) = kind {
                    models.open_catalogue_kind(kind, window, cx);
                } else {
                    models.open_kind = None;
                    models.connection_form = None;
                    models.form_subscriptions.clear();
                    models.manual_form = None;
                }
            }
            cx.notify();
        });
        let client = &cx.global::<RuntimeClient>().0;
        let _ = client.send(Command::Models(sovra_core::models::ModelCommand::Load));
        let _ = client.send(Command::Connections(
            sovra_core::connections::ConnectionCommand::Refresh,
        ));
        self.refresh(cx);
    }

    /// Opens the page of the connected apps, under Connections. What is open beside the
    /// chat stays as it is.
    pub(crate) fn open_connected_services(&mut self, cx: &mut Context<Self>) {
        self.state.select_tab(NavTab::Connections);
        self.models.update(cx, |models, cx| {
            models.groups_page = false;
            models.settings_open = false;
            models.home_open = false;
            models.connections_page = true;
            models.open_kind = Some(sovra_core::CatalogueKind::WebAddress);
            models.connection_form = None;
            models.form_subscriptions.clear();
            models.manual_form = None;
            cx.notify();
        });
        self.refresh(cx);
    }

    /// Leaves Connections and opens the on-this-computer download in Models.
    pub(crate) fn show_local_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // `select_tab(Models)` opens the model home and would close the download.
        self.state.select_tab(NavTab::Models);
        self.models.update(cx, |models, cx| {
            models.groups_page = false;
            models.connections_page = false;
            models.open_kind = None;
            models.settings_open = false;
            models.open_ollama_setup(window, cx);
        });
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Models(sovra_core::models::ModelCommand::Load));
        self.refresh(cx);
    }

    pub fn models(&self) -> Entity<crate::ModelsView> {
        self.models.clone()
    }

    /// Opens Models at **Your chat AI**: the chat AI, how long it thinks and an AI per
    /// question difficulty. This is where the My AIs page went. The section is the
    /// top of the model home, which opening Models shows from its top.
    pub fn open_chat_ai(&mut self, cx: &mut Context<Self>) {
        self.select_tab(NavTab::Models, cx);
    }

    /// The chat thinking picker Models and the composer both show.
    pub(crate) fn ai_tiers(&self) -> &Entity<crate::ai_tiers_view::AiTiersView> {
        &self.ai_tiers
    }

    /// Saves the chat thinking level without changing a difficulty's own model or level.
    pub(crate) fn choose_chat_thinking(
        &mut self,
        level: sovra_core::ai_tiers::ThinkingLevel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ai_tiers
            .update(cx, |view, cx| view.choose_chat_thinking(level, window, cx));
    }

    pub fn toggle_knowledge_times(&mut self, cx: &mut Context<Self>) {
        self.knowledge_times_open = !self.knowledge_times_open;
        self.refresh(cx);
    }

    /// A previous search must never hide the switch that revokes access.
    pub(crate) fn open_development_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(NavTab::Settings, cx);
        self.models.update(cx, |models, cx| {
            models.settings_search.update(cx, |input, cx| {
                input.set_value("Development mode", window, cx);
            });
            models
                .settings_scroll
                .set_offset(gpui_kit::Point::default());
            cx.notify();
        });
    }

    pub(crate) fn open_security_settings(
        &mut self,
        prompt: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(NavTab::Settings, cx);
        self.models.update(cx, |models, cx| {
            models.security_open = true;
            models.security_settings.update(cx, |view, cx| {
                view.prompt_notice = prompt;
                cx.notify();
            });
            cx.notify();
        });
    }

    pub(crate) fn lock_vault(&mut self, cx: &mut Context<Self>) {
        self.cancel_preparation(cx);
        self.voice_command(sovra_core::voice::VoiceCommand::Stop, cx);
        self.voice.open = false;
        self.workspace_loaded = false;
        self.close_plugin_workspace();
        self.stop_every_reply(cx);
        self.send_vault_command(sovra_core::VaultCommand::Lock, cx);
    }

    /// Ends every reply that still goes, as **Stop** does, and saves what there is of it.
    /// Locking and signing out take the chats out of the window, and nobody is there
    /// to see what a reply does after that.
    fn stop_every_reply(&mut self, cx: &mut Context<Self>) {
        self.state.observe_time(wall_time());
        for session_id in self.state.interrupt_every_reply() {
            self.persist_thread(&session_id, cx);
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::InterruptSession { session_id });
        }
    }

    fn maybe_load_workspace_data(&mut self, cx: &mut Context<Self>) {
        if self.workspace_loaded || self.state.vault.locked || !self.state.auth.is_signed_in() {
            return;
        }
        self.workspace_loaded = true;
        let client = &cx.global::<RuntimeClient>().0;
        if std::mem::take(&mut self.chats_put_away) {
            let _ = client.send(Command::LoadChatHistory);
        }
        let _ = client.send(Command::Teams(sovra_core::teams::TeamCommand::Load));
        let _ = client.send(Command::Projects(
            sovra_core::projects::ProjectCommand::Load,
        ));
        let _ = client.send(Command::Artifacts(
            sovra_core::artifacts::ArtifactCommand::Load,
        ));
        let _ = client.send(Command::Connections(
            sovra_core::connections::ConnectionCommand::Load,
        ));
        let _ = client.send(Command::Mcp(sovra_core::mcp::McpCommand::Load));
        let _ = client.send(Command::Schedule(ScheduleCommand::Load));
        let _ = client.send(Command::Group(sovra_core::group::GroupCommand::Load));
        // How each one's runs stand is told without being asked for, as soon as
        // workflows go on again.
        self.list_workflows(cx);
    }

    /// The next person here does not read what the last one asked for, or find
    /// that one's workflow open beside their chat.
    fn forget_workflows(&mut self, cx: &mut Context<Self>) {
        self.state.forget_workflows();
        self.workflows.forget();
        self.chat.plan_edits.clear();
        self.close_workflow(cx);
        self.workflow_pane.update(cx, |pane, _| pane.forget_typed());
        self.workflow_questions
            .update(cx, |questions, _| questions.forget());
    }

    fn clear_login_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [
            &self.login_password_input,
            &self.login_confirm_password_input,
            &self.login_encrypt_passphrase_input,
            &self.login_encrypt_confirm_input,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    pub(crate) fn open_advanced_signin(&mut self, cx: &mut Context<Self>) {
        self.advanced_signin.update(cx, |view, _| view.opened());
        self.advanced_signin_return_workspace =
            self.state.route == ScreenRoute::MainWorkspace && self.state.auth.is_signed_in();
        self.advanced_signin_open = true;
        self.state.route = ScreenRoute::Login;
        self.refresh(cx);
    }

    pub fn submit_login(&mut self, cx: &mut Context<Self>) {
        self.submit_login_inner(None, cx);
    }

    pub(crate) fn submit_login_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_login_inner(Some(window), cx);
    }

    fn submit_login_inner(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.state.auth.busy() {
            return;
        }
        let email = self.login_email_input.read(cx).value().to_string();
        let password = self.login_password_input.read(cx).value().to_string();
        let confirm_password = self
            .login_confirm_password_input
            .read(cx)
            .value()
            .to_string();
        let full_name = self.login_name_input.read(cx).value().to_string();
        let creating = self.state.auth.creating_account(self.login_create_account);
        self.pending_setup_encryption = None;
        if creating {
            if !password.is_empty() && password != confirm_password {
                self.state.auth.error = Some((
                    sovra_core::auth::AuthField::Password,
                    "Those two passwords don't match. Check for typos and try again.".into(),
                ));
                if let Some(window) = window {
                    self.login_confirm_password_input
                        .read(cx)
                        .focus_handle(cx)
                        .focus(window, cx);
                }
                self.refresh(cx);
                return;
            }
            if self.login_encrypt_enabled && !self.state.vault.enabled {
                let passphrase = if password.is_empty() {
                    let enc = self
                        .login_encrypt_passphrase_input
                        .read(cx)
                        .value()
                        .to_string();
                    let enc_confirm = self
                        .login_encrypt_confirm_input
                        .read(cx)
                        .value()
                        .to_string();
                    let strength = sovra_core::auth::password_strength(&enc);
                    if !strength.accepted() {
                        self.state.auth.error = Some((
                            sovra_core::auth::AuthField::General,
                            strength.label().into(),
                        ));
                        if let Some(window) = window {
                            self.login_encrypt_passphrase_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        }
                        self.refresh(cx);
                        return;
                    }
                    if enc != enc_confirm {
                        self.state.auth.error = Some((
                            sovra_core::auth::AuthField::General,
                            "Those two encryption passphrases don't match. Check for typos and try again.".into(),
                        ));
                        if let Some(window) = window {
                            self.login_encrypt_confirm_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        }
                        self.refresh(cx);
                        return;
                    }
                    enc
                } else {
                    let strength = sovra_core::auth::password_strength(&password);
                    if !strength.accepted() {
                        self.state.auth.error = Some((
                            sovra_core::auth::AuthField::Password,
                            strength.label().into(),
                        ));
                        if let Some(window) = window {
                            self.login_password_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        }
                        self.refresh(cx);
                        return;
                    }
                    password.clone()
                };
                let unlock_mode = if self.state.vault.keychain_available {
                    self.login_encrypt_unlock_mode
                } else {
                    sovra_core::vault::UnlockMode::PassphraseEveryLaunch
                };
                self.pending_setup_encryption = Some((passphrase, unlock_mode));
            }
        }
        let command = if creating {
            sovra_core::AuthCommand::CreateAccount {
                email,
                password,
                full_name,
            }
        } else {
            sovra_core::AuthCommand::SignIn { email, password }
        };
        self.submit_auth(command, cx);
    }

    pub(crate) fn continue_local_profile(&mut self, account_id: String, cx: &mut Context<Self>) {
        self.login_create_account = false;
        self.login_add_password = false;
        self.submit_auth(
            sovra_core::AuthCommand::ContinueLocalProfile { account_id },
            cx,
        );
    }

    pub(crate) fn continue_as_guest(&mut self, cx: &mut Context<Self>) {
        if self.state.auth.busy() {
            return;
        }
        self.submit_auth(sovra_core::AuthCommand::ContinueAsGuest, cx);
    }

    pub(crate) fn toggle_login_add_password(
        &mut self,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.login_add_password = checked;
        if checked {
            self.login_email_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        } else {
            for input in [
                &self.login_email_input,
                &self.login_password_input,
                &self.login_confirm_password_input,
            ] {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        cx.notify();
    }

    fn focus_login_primary(&self, window: &mut Window, cx: &mut Context<Self>) {
        let creating = self.state.auth.creating_account(self.login_create_account);
        let target = if creating {
            &self.login_name_input
        } else {
            &self.login_email_input
        };
        target.read(cx).focus_handle(cx).focus(window, cx);
    }

    pub(crate) fn switch_login_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.auth.busy() {
            return;
        }
        self.login_create_account = !self.login_create_account;
        self.login_add_password = false;
        self.login_encrypt_enabled = false;
        self.pending_setup_encryption = None;
        self.state.auth.error = None;
        for input in [
            &self.login_name_input,
            &self.login_email_input,
            &self.login_password_input,
            &self.login_confirm_password_input,
            &self.login_encrypt_passphrase_input,
            &self.login_encrypt_confirm_input,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.focus_login_primary(window, cx);
        cx.notify();
    }

    fn submit_auth(&mut self, command: sovra_core::AuthCommand, cx: &mut Context<Self>) {
        self.state.apply_auth(&sovra_core::AuthEvent::Submitting);
        if let Err(error) = cx.global::<RuntimeClient>().0.send(Command::Auth(command)) {
            self.state.apply_auth(&sovra_core::AuthEvent::Failed {
                field: sovra_core::auth::AuthField::General,
                message: error.to_string(),
            });
        }
        self.refresh(cx);
    }

    /// Opens Google Sign-In: the runtime builds the consent URL and the
    /// loopback listener; the browser opens when it reports back.
    pub fn start_google_signin(&mut self, cx: &mut Context<Self>) {
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(sovra_core::AuthCommand::StartGoogleSignIn));
        cx.notify();
    }

    pub(crate) fn open_google_page(cx: &mut Context<Self>) {
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(sovra_core::AuthCommand::OpenGoogleSignInPage));
    }

    pub fn cancel_google_signin(&mut self, cx: &mut Context<Self>) {
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(sovra_core::AuthCommand::CancelGoogleSignIn));
        self.state
            .apply_auth(&sovra_core::AuthEvent::GoogleSignInCancelled);
        self.refresh(cx);
    }

    /// Metadata about sidebar pages for paired phone snapshots.
    pub(crate) fn nav_tabs_snapshot(&self, cx: &App) -> serde_json::Value {
        let connections_summary = self.models.read(cx).connection_nav_summary();
        crate::sidebar::nav_tabs_snapshot(&self.state, connections_summary.as_deref())
    }

    pub fn logout(&mut self, cx: &mut Context<Self>) {
        if crate::remote_control_view::decline_phone_action(
            "Sign out directly on your computer.",
            cx,
        ) {
            return;
        }
        self.cancel_preparation(cx);
        self.voice_command(sovra_core::voice::VoiceCommand::Stop, cx);
        self.voice.open = false;
        self.login_create_account = false;
        self.login_add_password = false;
        self.login_encrypt_enabled = false;
        self.pending_setup_encryption = None;
        self.vault_enabling_from_setup = false;
        self.pending_focus_login = true;
        self.advanced_signin_open = false;
        self.advanced_signin_return_workspace = false;
        self.workspace_loaded = false;
        self.stop_every_reply(cx);
        self.chats_put_away = true;
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(sovra_core::AuthCommand::SignOut));
        self.state.logout();
        self.close_plugin_workspace();
        self.forget_workflows(cx);
        self.refresh(cx);
    }

    /// Sends what the person wrote in the message box.
    pub fn submit_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.the_box_is_typed(cx);
        self.submit_the_box(typed, window, cx);
    }

    /// Sends what the message box holds. `typed` says whether the person wrote it there:
    /// only such a message can name a skill they keep for themselves.
    pub(crate) fn submit_the_box(
        &mut self,
        typed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.state.typing(typed);
        self.carry_out_the_box(window, cx);
        self.state.typing(before);
    }

    fn carry_out_the_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.observe_time(wall_time());
        if self.accept_project_suggestion(window, cx) {
            return;
        }
        let mut text = self.composer_input.read(cx).value().to_string();
        // Of the whole message: what is left of it below may stand nowhere by itself.
        let from = self.state.mark_of_sent(&text);
        if let Some(reference) = self.project_reference(&text) {
            let (id, question) = match reference {
                Ok(found) => found,
                Err(message) => {
                    self.skill_menu.notice = Some(message.into());
                    cx.notify();
                    return;
                }
            };
            if self
                .state
                .file_drafts
                .get(&self.state.session_id)
                .is_some_and(|draft| !draft.files.is_empty())
            {
                self.skill_menu.notice = Some(
                    "Open the project before adding files, or remove these attachments first."
                        .into(),
                );
                cx.notify();
                return;
            }
            if self.state.active_tab == NavTab::Projects
                && self.state.chat_project().is_some_and(|p| p.id != id)
            {
                self.skill_menu.notice = Some("This chat belongs to another project. Open Chat to choose a different one. Your message is still here.".into());
                cx.notify();
                return;
            }
            let free = self.free_for_a_phone(cx);
            if self.state.chat_project().is_none_or(|p| p.id != id) {
                // A question is sent there at once, so **Just me** has to hold. Another
                // group does not: a project that is named has its own.
                let asks = !question.is_empty();
                let choice = self.state.chat_for().unseen();
                let choice = if asks { choice } else { ChatFor::Unchosen };
                if asks && !self.may_go_to_new_chat(Some(&id), choice, from, window, cx) {
                    return;
                }
                self.clear_composer(window, cx);
                self.start_project_chat_for(&id, choice, window, cx);
                if self.state.chat_project().is_none_or(|p| p.id != id) {
                    self.put_words(&text, free, window, cx);
                    self.note_put_back(&text, from);
                    self.skill_menu.notice = Some(
                        "I couldn’t open that project. Your message hasn’t been sent. Open Projects and choose it there.".into(),
                    );
                    cx.notify();
                    return;
                }
                let draft = self.composer_input.read(cx).value().to_string();
                if !draft.is_empty() && !question.is_empty() {
                    let free = free && self.nobody_typed_the_draft(cx);
                    self.put_words(&format!("{draft}\n{question}"), free, window, cx);
                    self.note_put_back(question, from);
                    self.project_draft_notice(
                        "This project already had a draft. Review both parts before sending.",
                        window,
                        cx,
                    );
                    return;
                }
                if question.is_empty() {
                    return;
                }
            }
            self.put_words(question, free, window, cx);
            self.note_put_back(question, from);
            text = question.into();
        }
        if self.project_navigation(&text, window, cx) {
            return;
        }
        if self.state.chat_project().is_some()
            && matches!(
                text.trim().to_ascii_lowercase().as_str(),
                "project help" | "help" | "project skills"
            )
        {
            text = "What can I do in this project?".into();
        }
        // Opening another helpers' room would lose the current project's
        // source switches. File lookups stay in this conversation.
        if let Ok(Some(invocation)) = self.skills.resolve(&text)
            && matches!(
                invocation.skill.kind,
                sovra_core::skills::SkillKind::Action(sovra_core::skills::SkillAction::TeamChat)
            )
            && self.state.is_project_document_request(invocation.arguments)
        {
            text = invocation.arguments.into();
        }
        if self.submit_workflow(&text, window, cx) || self.show_named_workflow(&text, window, cx) {
            return;
        }
        // Pressing Enter on an empty box while a skill's help card is open triggers
        // its primary action (or in-chat connector setup), giving full keyboard access
        // even in tiny windows at 200% text scale.
        if text.trim().is_empty()
            && let Some(help_name) = self.skill_menu.help.clone()
            && let Some(skill) = self.skills.find(&help_name).cloned()
            && skill.enabled
        {
            if let Some(setup) = self.live_connector_setup(&skill, cx)
                && !setup.ready
            {
                if setup.phase != sovra_core::skills::ConnectorPhase::Installing
                    && let Some(id) = skill.required_connector()
                {
                    if setup.can_install_in_chat {
                        self.start_connector_install(id, cx);
                    } else {
                        self.open_connector_fallback(id, window, cx);
                    }
                }
                return;
            }
            if let sovra_core::skills::SkillKind::Action(action) = skill.kind {
                self.skill_menu.help = None;
                self.run_skill_action(action, "", window, cx);
                return;
            }
            if skill.kind == sovra_core::skills::SkillKind::Procedure {
                self.skill_menu.help = None;
                self.stage_skill(&skill.name, "", window, cx);
                return;
            }
            if let sovra_core::skills::SkillKind::Workspace { plugin_id } = &skill.kind {
                self.skill_menu.help = None;
                self.open_plugin_workspace(plugin_id.clone(), cx);
                return;
            }
        }
        // Remote phones handle bare `/<skill>` help locally and only send a bare
        // slash command when the person explicitly chose "Open …" or "Use skill".
        // In an open project, /project-help already asks for the local command list.
        let project_guide = self.state.chat_project().is_some()
            && text.trim().eq_ignore_ascii_case("/project-help");
        let remote_action = Self::is_bare_remote_command(&text, cx);
        if !remote_action
            && !project_guide
            && let Some(skill) = self.skills.help_for(&text)
        {
            let name = skill.name.clone();
            self.clear_composer(window, cx);
            self.show_skill_help(name, cx);
            return;
        }
        if !remote_action && !project_guide && self.accept_skill_suggestion(true, window, cx) {
            return;
        }
        match self.skills.resolve(&text) {
            Ok(Some(invocation)) => {
                if let sovra_core::skills::SkillKind::Workspace { plugin_id } =
                    &invocation.skill.kind
                {
                    self.open_plugin_workspace(plugin_id.clone(), cx);
                    return;
                }
                if let sovra_core::skills::SkillKind::Action(action) = invocation.skill.kind {
                    self.note_put_back(invocation.arguments, from);
                    self.run_skill_action(action, invocation.arguments, window, cx);
                    return;
                }
                // An explicit procedure uses the skill-aware orchestrator even
                // when this chat was with helpers.
                self.state.set_room(sovra_core::teams::TeamRoom::ordinary());
            }
            Ok(None) => {}
            Err(error) => {
                self.skill_menu.notice = Some(error.to_string());
                cx.notify();
                return;
            }
        }
        if !self.link_project_draft(cx) {
            return;
        }
        if self
            .state
            .file_drafts
            .get(&self.state.session_id)
            .is_some_and(|draft| !draft.files.is_empty())
        {
            if self.state.is_generating {
                return;
            }
            let Some(files) = self
                .state
                .file_drafts
                .get(&self.state.session_id)
                .and_then(sovra_core::files::AttachmentDraft::ready)
            else {
                return;
            };
            if let Err(setup) = self.models.read(cx).state.model_for_files(&files) {
                self.open_file_model_setup(setup.purpose, window, cx);
                return;
            }
            let prompt = if text.trim().is_empty() {
                "Please help me understand these files.".to_owned()
            } else {
                text
            };
            let ids = files.iter().map(|file| file.id.clone()).collect();
            self.state
                .sending_from_phone(crate::remote_control_view::is_remote_input(cx));
            let sent = self.state.submit_file_prompt(&prompt, files);
            self.state.sending_from_phone(false);
            if sent {
                self.state.file_drafts.remove(&self.state.session_id);
                self.clear_composer(window, cx);
                self.chat.follow_latest();
                let _ = cx.global::<RuntimeClient>().0.send(Command::RunWithFiles {
                    context: Some(self.state.turn_context()),
                    session_id: self.state.session_id.clone(),
                    prompt,
                    attachment_ids: ids,
                });
                self.persist_active_thread(cx);
                self.refresh(cx);
            }
            return;
        }

        if text.trim().is_empty() {
            return;
        }
        // Building or changing code happens beside the files, so Code takes it.
        // Words about a workflow, or about the plan for one, stay in its chat.
        let coding_enabled = self
            .skills
            .find(sovra_core::CODING_SKILL)
            .is_some_and(|skill| skill.enabled);
        // So do words that nobody typed and that can hold what a group shared.
        let typed = self.state.person_types();
        if self.state.room == sovra_core::teams::TeamRoom::Ordinary
            && !self.state.talks_about_a_workflow()
            && !self.state.is_local_project_request(&text)
            && !self.state.is_project_document_request(&text)
            && let Some(text) = self.state.words_for_code(&text, typed)
        {
            // The last few messages say what "it" is in "start a project on it".
            let earlier = self.state.earlier_for_code().messages;
            let earlier: Vec<&str> = earlier.iter().map(String::as_str).collect();
            if let Some((_, plan)) =
                sovra_core::code_preparation::project_entry(&text, &earlier, coding_enabled)
            {
                self.prepare_project(text, plan, window, cx);
                return;
            }
            match sovra_core::code::entry::code_entry(&text, &earlier, coding_enabled) {
                Some(sovra_core::code::entry::CodeEntry::Open) => {
                    self.clear_composer(window, cx);
                    self.open_empty_code(cx);
                    return;
                }
                Some(sovra_core::code::entry::CodeEntry::NewProject(project)) => {
                    self.clear_composer(window, cx);
                    let chat_pi = self.chat_pi_reference();
                    self.route_project(project, chat_pi.as_ref(), cx);
                    return;
                }
                None => {}
            }
        }
        if !self.state.is_local_project_request(&text)
            && crate::chat_view::needs_setup(&self.state)
            && matches!(
                self.state.setup_stage,
                sovra_core::models::SetupStage::NeedsModelKey { .. }
            )
        {
            self.handle_llm_setup_action("selected-key", window, cx);
            return;
        }
        self.clear_composer(window, cx);
        self.send_prompt_text(&text, window, cx);
    }

    pub fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session_id = self.state.session_id.clone();
        let original = self.composer_input.read(cx).value().to_string();
        let remaining = self
            .skills
            .resolve(&original)
            .ok()
            .flatten()
            .filter(|invocation| {
                invocation.skill.kind
                    == sovra_core::skills::SkillKind::Action(
                        sovra_core::skills::SkillAction::AddFiles,
                    )
            })
            .map(|invocation| invocation.arguments.to_owned());
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add to chat".into()),
        });
        self.file_picker = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |shell, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if !paths.is_empty()
                        && shell.state.session_id == session_id
                        && shell.composer_input.read(cx).value().as_ref() == original
                        && let Some(remaining) = remaining
                    {
                        shell.fill_composer_draft(&remaining, window, cx);
                    }
                    shell.add_files_to_session(&session_id, paths, cx);
                }
                Ok(Ok(None)) => {}
                _ => {
                    shell
                        .state
                        .file_drafts
                        .entry(session_id)
                        .or_default()
                        .notice =
                        Some("The file picker couldn't open. Please try Add files again.".into());
                    shell.refresh(cx);
                }
            });
        }));
    }

    /// File picks, pastes and drops share the same attachment preparation path.
    pub fn add_files(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.add_files_to_session(&self.state.session_id.clone(), paths, cx);
    }

    pub(crate) fn add_pasted_image(&mut self, image: &gpui_kit::Image, cx: &mut Context<Self>) {
        use sovra_core::files::{FileCommand, FileError, FilePrepared, MAX_FILE_BYTES};

        let session_id = self.state.session_id.clone();
        let id = self.next_file_id();
        let draft = self
            .state
            .file_drafts
            .entry(session_id.clone())
            .or_default();
        let name = format!("Pasted picture.{}", image.format.extension());
        if image.bytes.len() as u64 > MAX_FILE_BYTES {
            draft.notice = Some("Copy a picture of at most 20 MB.".into());
        } else if draft.begin(id.clone(), name.clone())
            && cx
                .global::<RuntimeClient>()
                .0
                .send(Command::Files(FileCommand::PreparePastedImage {
                    session_id: session_id.clone(),
                    id: id.clone(),
                    name,
                    image: image.bytes.clone().into(),
                }))
                .is_err()
        {
            draft.apply(&FilePrepared {
                session_id,
                id,
                result: Err(FileError(
                    "The file reader is unavailable. Please try again.".into(),
                )),
            });
        }
        self.refresh(cx);
    }

    pub(crate) fn add_phone_photo(
        &mut self,
        session_id: &str,
        jpeg: sovra_core::development::PhonePhoto,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(jpeg.0)
            .map_err(|_| "This photo could not be read.")?;
        if !bytes.starts_with(b"\xff\xd8\xff") {
            return Err("Choose a JPEG photo.");
        }
        let id = self.next_file_id();
        let draft = self.state.file_drafts.entry(session_id.into()).or_default();
        if !draft.begin(id.clone(), "Phone photo.jpg".into()) {
            return Err("Remove an attachment before adding another photo.");
        }
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Files(
                sovra_core::files::FileCommand::PreparePhoto {
                    session_id: session_id.into(),
                    id: id.clone(),
                    jpeg: bytes.into(),
                },
            ))
            .is_err()
        {
            draft.remove(&id);
            return Err("The file reader is unavailable.");
        }
        self.refresh(cx);
        Ok(())
    }

    fn next_file_id(&mut self) -> String {
        self.next_attachment_id += 1;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        format!("file-{stamp}-{}", self.next_attachment_id)
    }

    fn add_files_to_session(
        &mut self,
        session_id: &str,
        paths: Vec<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            let id = self.next_file_id();
            let name = path
                .file_name()
                .map_or_else(|| "File".into(), |name| name.to_string_lossy().into_owned());
            let draft = self.state.file_drafts.entry(session_id.into()).or_default();
            if !draft.begin(id.clone(), name) {
                break;
            }
            if cx
                .global::<RuntimeClient>()
                .0
                .send(Command::Files(sovra_core::files::FileCommand::Prepare {
                    session_id: session_id.into(),
                    id: id.clone(),
                    path,
                }))
                .is_err()
            {
                draft.apply(&sovra_core::files::FilePrepared {
                    session_id: session_id.into(),
                    id,
                    result: Err(sovra_core::files::FileError(
                        "The file reader is unavailable. Please try again.".into(),
                    )),
                });
            }
        }
        self.refresh(cx);
    }

    pub fn remove_attachment(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.state.file_drafts.get_mut(&self.state.session_id) {
            draft.remove(id);
        }
        let _ = cx.global::<RuntimeClient>().0.send(Command::Files(
            sovra_core::files::FileCommand::Discard { id: id.into() },
        ));
        self.refresh(cx);
    }

    pub fn open_file_model_setup(
        &mut self,
        purpose: sovra_core::files::ModelPurpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(NavTab::Models, cx);
        self.models.update(cx, |models, cx| {
            models.open_for_purpose(purpose, window, cx);
            let preferences = &models.state.preferences;
            let key = preferences.purposes.get(&purpose).or_else(|| {
                (purpose == sovra_core::files::ModelPurpose::Documents)
                    .then_some(preferences.active.as_ref())
                    .flatten()
            });
            if let Some(key) = key
                && let Some(connection) = models
                    .state
                    .connections
                    .iter()
                    .find(|c| c.id == key.connection_id && !c.is_ready())
            {
                models.open_model_key(connection.clone(), Some(key.clone()), window, cx);
            }
        });
    }

    pub(crate) fn clear_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.skill_menu = crate::skill_menu::MenuState::default();
        if self.box_is_left_alone() {
            return;
        }
        self.phone_words.forget(&self.state.session_id);
        self.composer_input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    pub fn fill_composer_draft(
        &mut self,
        draft: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owned = draft.to_owned();
        let end = owned.len();
        self.skill_menu = crate::skill_menu::MenuState::default();
        // They take the place of a draft of this chat that was still to be drawn, too.
        // The next frame would put it back over them.
        self.pending_composer_text = None;
        self.composer_input.update(cx, |input, cx| {
            input.replace_all(owned, window, cx);
            input.set_selected_range(end..end, cx);
        });
        self.annotate_skill(window, cx);
        self.refresh(cx);
    }

    /// Writes the message in the box anew: a shortcut or a project's name in it was
    /// completed, or a shortcut was carried out and only its words are left.
    /// [`Self::offer_words`] is for words that have nothing to do with it.
    pub(crate) fn rewrite_words(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.box_is_left_alone() {
            return;
        }
        let free = self.free_for_a_phone(cx);
        self.put_words(words, free, window, cx);
    }

    /// Fills the message box, and says whether nobody at the computer typed the words.
    pub(crate) fn put_words(
        &mut self,
        words: &str,
        free: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fill_composer_draft(words, window, cx);
        self.phone_words.put(&self.state.session_id, words, free);
    }

    /// Whether a phone pressed just now and nobody typed what the message box holds.
    pub(crate) fn free_for_a_phone(&self, cx: &App) -> bool {
        crate::remote_control_view::is_remote_input(cx) && self.nobody_typed_the_draft(cx)
    }

    /// Whether the open chat's message box is empty, or holds what a press on a phone
    /// put there and nobody has touched since.
    pub(crate) fn nobody_typed_the_draft(&self, cx: &App) -> bool {
        let live = self.composer_input.read(cx).value();
        let held = self.pending_composer_text.as_deref().unwrap_or(&live);
        self.phone_words.free(&self.state.session_id, held)
    }

    /// Populate and submit the Chat composer for an atomic phone request.
    /// Dismisses autocomplete so bare `/skill` or `@project` text submits directly
    /// instead of only inserting a suggestion chip.
    pub(crate) fn submit_phone_chat(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (String, Option<PhoneHears>) {
        // Whatever Sovra leaves of the message in the box is the phone's, unless the
        // very same words were typed here before.
        let free = self.nobody_typed_the_draft(cx);
        // The message takes the place of a draft that was still to be drawn, too.
        self.pending_composer_text = None;
        self.put_words(text, free, window, cx);
        self.skill_menu.dismissed = true;
        self.skill_menu.notice = None;
        let asked_in = self.state.session_id.clone();
        let held = self.state.messages.len() + self.state.queued_prompts.len();
        self.message_waits = None;
        self.taken = None;
        // A phone sends the name of a place as a message when it is pressed there, and the
        // example of a skill that the AI or somebody else made.
        let pressed =
            sovra_core::remote_control::activity::names_a_place(text, &self.state.messages)
                || self.skills.holds_anothers_example(text);
        // It may send what the box held, and the AI can have written that.
        let typed = !pressed && self.the_box_is_typed(cx);
        self.submit_the_box(typed, window, cx);
        let waits = self.message_waits.take();
        let said: Vec<String> = (self.taken.take().into_iter())
            .chain(waits.map(|waits| waits.words().to_owned()))
            .collect();
        let hears = if said.is_empty() {
            let notice = self.skill_menu.notice.clone();
            notice
                .or_else(|| self.left_unsent(&asked_in, held, cx))
                .map(PhoneHears::NotTaken)
        } else {
            // It was taken, so it is never said that it was not.
            Some(PhoneHears::Told(said.join(" ")))
        };
        (self.state.session_id.clone(), hears)
    }

    /// Says beside the message box what Sovra does about a request it has taken. A phone
    /// that sent it hears the same, and not that it has to send it again. Why something
    /// did not happen is put into `skill_menu.notice` alone.
    pub(crate) fn say_taken(&mut self, words: impl Into<String>, cx: &mut Context<Self>) {
        let words = words.into();
        self.skill_menu.notice = Some(words.clone());
        self.taken = Some(words.clone());
        // A phone's words were put into the box a moment ago. The window hears of that
        // only after this, and clears what stood there about older words. So it is said
        // once more: a phone app that does not know `told` shows what stands here.
        let (shell, chat) = (cx.weak_entity(), self.state.session_id.clone());
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                if shell.state.session_id == chat && shell.skill_menu.notice.is_none() {
                    shell.skill_menu.notice = Some(words);
                    cx.notify();
                }
            });
        });
        cx.notify();
    }

    /// What a phone is told when words of its message still wait here and nothing
    /// else said so. It keeps the message then, so nothing of it is lost.
    fn left_unsent(&self, asked_in: &str, said: usize, cx: &App) -> Option<String> {
        let live = self.composer_input.read(cx).value();
        let left = if self.state.session_id != asked_in {
            self.text_drafts.get(asked_in).map_or("", String::as_str)
        } else if self.state.messages.len() + self.state.queued_prompts.len() > said {
            return None;
        } else {
            self.pending_composer_text.as_deref().unwrap_or(&live)
        };
        if left.trim().is_empty() || !self.phone_words.free(asked_in, left) {
            return None;
        }
        let code = (self.state.active_tab == NavTab::Code)
            .then(|| self.code_view.read(cx).words_to_send())
            .flatten();
        // Somebody is writing there: Code asks them, and the phone hears why.
        if let Some(words) = code
            && let Some(open) = self.state.code.active_session()
            && self.code_view.read(cx).would_replace_draft(open, words, cx)
        {
            return Some(
                "Nothing was sent. Send or clear the draft in Code on your computer first.".into(),
            );
        }
        Some(match code {
            Some(words) => format!(
                "Nothing was sent yet. “{}” is in the message box on Code. Open Code and send it there.",
                crate::phone_words::quoted(words)
            ),
            None => format!(
                "Nothing was sent. “{}” is still in the message box on your computer. Finish it and send it there.",
                crate::phone_words::quoted(left)
            ),
        })
    }

    fn say_enabled(&self) -> bool {
        self.skills.find("say").is_some_and(|skill| {
            skill.enabled
                && skill.kind
                    == sovra_core::skills::SkillKind::Action(sovra_core::skills::SkillAction::Say)
        })
    }

    fn observe_voice(&mut self, event: &sovra_core::voice::VoiceEvent, cx: &mut Context<Self>) {
        let was_playing = self.voice.state.message_id.is_some();
        self.voice.state.apply(event);
        match event {
            sovra_core::voice::VoiceEvent::Changed(state) => {
                if self.voice.awaiting_playback
                    && (state.message_id.is_some() || state.notice.is_some())
                {
                    self.voice.awaiting_playback = false;
                    self.voice.open = self.voice.say_panel != crate::voice_view::SayPanel::Inactive
                        || state.notice.is_some()
                        || self.voice.open;
                }
                if was_playing && state.activity == sovra_core::voice::VoiceActivity::Idle {
                    self.voice.open = self.voice.say_panel != crate::voice_view::SayPanel::Inactive
                        || state.notice.is_some();
                }
                if state.ready()
                    && self.voice.say_panel == crate::voice_view::SayPanel::PlayAfterSetup
                {
                    self.voice.say_panel = crate::voice_view::SayPanel::Controls;
                    if self.say_enabled()
                        && let Some((id, text)) = self.voice.selected_message.take()
                    {
                        self.read_aloud(id, text, true, cx);
                    }
                }
                if state.activity == sovra_core::voice::VoiceActivity::Recording {
                    self.voice.levels.rotate_left(1);
                    self.voice.levels[8] = state.input_level;
                } else {
                    self.voice.levels.fill(0);
                }
                if state.activity == sovra_core::voice::VoiceActivity::Idle
                    && !state.can_retry
                    && self
                        .voice
                        .pending
                        .as_ref()
                        .is_some_and(|(request, session)| {
                            state.recording_request.as_ref() == Some(&(session.clone(), *request))
                        })
                {
                    if state.notice.is_some() {
                        self.voice.open = true;
                    }
                    self.voice.pending = None;
                }
            }
            sovra_core::voice::VoiceEvent::RecordingRejected {
                session_id,
                request_id,
                notice,
            } => {
                if self.voice.pending.as_ref() == Some(&(*request_id, session_id.clone())) {
                    self.voice.pending = None;
                    self.voice.state.notice = Some(notice.clone());
                }
            }
            sovra_core::voice::VoiceEvent::Transcript { .. } => {}
        }
        if let sovra_core::voice::VoiceEvent::Transcript {
            session_id,
            request_id,
            text,
        } = event
        {
            if self.voice.pending.as_ref() != Some(&(*request_id, session_id.clone())) {
                return;
            }
            self.voice.pending = None;
            self.voice.open = false;
            if self.state.session_id == *session_id {
                let latest = self.pending_composer_text.as_deref().map_or_else(
                    || self.composer_input.read(cx).value().to_string(),
                    str::to_owned,
                );
                self.pending_composer_text =
                    Some(sovra_core::voice::append_transcript(&latest, text));
            } else {
                let draft = self.text_drafts.entry(session_id.clone()).or_default();
                *draft = sovra_core::voice::append_transcript(draft, text);
            }
            self.voice.state.notice =
                Some("Words added to your chat draft. Review them before sending.".into());
        }
    }

    /// Starts a slash command in the message box without losing what is typed:
    /// an empty box gets the command, typed words get it in front, and a box
    /// that already starts with a command is only focused.
    pub fn start_composer_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.draft_in_the_box(cx);
        if typed.trim().is_empty() {
            self.offer_words(command, window, cx);
        } else if !typed.trim_start().starts_with('/') {
            let draft = format!("{}{}", command, typed.trim_start());
            self.offer_words(&draft, window, cx);
        }
        self.return_to_message_box(window, cx);
    }

    /// Sends the words on a button that the AI wrote. They go out as the person's
    /// message, so a `/name` in them neither starts a skill nor names one.
    pub(crate) fn send_ai_words(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let words = sovra_core::skills::without_shortcuts(words);
        self.send_prompt_text(&words, window, cx);
    }

    /// Sends words of something that is not an answer in this chat, such as a screen or a
    /// workflow. `of` says whose they can be.
    pub(crate) fn send_words_of(
        &mut self,
        of: Pressed,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.state.pressing(of);
        self.send_prompt_text(words, window, cx);
        self.state.pressing(before);
    }

    pub fn send_prompt_text(&mut self, prompt: &str, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.observe_time(wall_time());
        if !prompt.trim().is_empty() {
            if !self.link_project_draft(cx) {
                return;
            }
            self.chat.follow_latest();
        }
        self.message_waits = None;
        self.state
            .sending_from_phone(crate::remote_control_view::is_remote_input(cx));
        let dispatched = self.state.submit_prompt(prompt);
        self.state.sending_from_phone(false);
        if let Some(dispatched) = dispatched {
            self.dispatch_runtime_prompt(&dispatched, cx);
        } else if !prompt.trim().is_empty() {
            self.message_waits = self.state.last_message_waits();
            if self.state.points_at_the_plan() {
                self.chat.show_waiting_plan(&self.state);
            }
        }
        self.persist_active_thread(cx);
        self.refresh(cx);
    }

    /// `/build-ui` typed on the Code page: the same words, sent in a new chat. With
    /// nothing described yet, the command waits in the message box for the rest.
    pub(crate) fn build_screen_in_chat(
        &mut self,
        description: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_new_chat(window, cx);
        let text = format!("/build-ui {description}");
        let waits = description.trim().is_empty();
        let free = waits && self.free_for_a_phone(cx);
        self.phone_words.put(&self.state.session_id, &text, free);
        self.composer_input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        if !waits {
            self.submit_composer(window, cx);
        }
    }

    pub fn start_new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.begin_chat(|state| drop(state.start_new_chat()), window, cx);
        if self.left_for_a_task.as_ref() == Some(&self.state.session_id) {
            self.left_for_a_task = None;
            self.put_back(words);
        }
    }

    /// An empty chat for a button that is about something else than New chat. What was
    /// typed in it before and not sent is still there.
    pub(crate) fn open_empty_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_empty_chat_for(ChatFor::Unchosen, window, cx);
    }

    /// The same for something from a chat with this choice.
    pub(crate) fn open_empty_chat_for(
        &mut self,
        choice: ChatFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = |state: &mut WorkspaceState| drop(state.start_new_chat_for(choice));
        let words = self.begin_chat(open, window, cx);
        self.put_back(words);
    }

    /// What [`Self::begin_chat`] gives back goes into the message box again.
    fn put_back(&mut self, words: Option<(String, bool)>) {
        if let Some((words, free)) = words {
            self.phone_words.put(&self.state.session_id, &words, free);
            self.pending_composer_text = Some(words);
        }
    }

    /// Starts a new chat with an empty message box. Core may use an empty chat again:
    /// gives back what was typed in it, and whether nobody at the computer typed it.
    fn begin_chat(
        &mut self,
        open: impl FnOnce(&mut WorkspaceState),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(String, bool)> {
        self.cancel_preparation(cx);
        self.state.observe_time(wall_time());
        self.history_overlay_open = false;
        let previous = self.state.session_id.clone();
        open(&mut self.state);
        self.greet_anew(cx);
        self.keep_text_draft(&previous, cx);
        let words = self.text_drafts.remove(&self.state.session_id);
        let words = words.map(|words| {
            let free = self.phone_words.free(&self.state.session_id, &words);
            (words, free)
        });
        self.pending_composer_text = None;
        self.forget_pending_delete(cx);
        // Core may reuse an empty thread; New chat still starts a fresh introduction.
        self.started_chat_drafts.remove(&self.state.session_id);
        self.persist_thread(&previous, cx);
        self.clear_composer(window, cx);
        // The chat screen is selected before focus, so the message box exists
        // to receive the next keystroke from any page or field.
        self.select_tab(NavTab::Chat, cx);
        self.return_to_message_box(window, cx);
        self.refresh(cx);
        words
    }

    /// Tells the runtime which conversation is on screen whenever that changes, by any
    /// path (new chat, history, delete, restore), so a paired phone's chat list names
    /// the one its typing goes into. Checked each render instead of at every switch so
    /// no new switching path can forget it. Only while phone control is on: no phone
    /// reads it otherwise, and turning control on announces the current one before any
    /// phone can pair.
    fn announce_open_chat(&mut self, cx: &mut Context<Self>) {
        if self.state.remote_control.generation.is_none() {
            self.announced_open_chat = None;
            return;
        }
        if self.announced_open_chat.as_deref() == Some(self.state.session_id.as_str()) {
            return;
        }
        let session_id = self.state.session_id.clone();
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::ConversationShown {
                session_id: session_id.clone(),
            });
        self.announced_open_chat = Some(session_id);
    }

    /// Opens an empty chat inside a project, ready to type in.
    pub(crate) fn start_project_chat(
        &mut self,
        project_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.start_project_chat_for(project_id, ChatFor::Unchosen, window, cx)
    }

    /// The same for something from a chat with this choice.
    pub(crate) fn start_project_chat_for(
        &mut self,
        project_id: &str,
        choice: ChatFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.state.observe_time(wall_time());
        self.history_overlay_open = false;
        self.remember_regular_chat();
        let previous = self.state.session_id.clone();
        let Some(thread) = self.state.start_project_chat_for(project_id, choice) else {
            return false;
        };
        // The runtime must know the chat is in the project before its first
        // message arrives, and commands are handled in the order they are sent.
        let sent = self.project_command(
            sovra_core::projects::ProjectCommand::AddChat {
                id: project_id.to_owned(),
                session_id: thread.id.clone(),
            },
            cx,
        );
        self.state.projects.open = Some(project_id.to_owned());
        self.select_tab(NavTab::Projects, cx);
        if self.state.session_id == previous {
            // The empty chat is the one that is open already. Its message is in the box.
            self.return_to_message_box(window, cx);
            self.refresh(cx);
            return sent;
        }
        self.keep_text_draft(&previous, cx);
        let draft = self.text_drafts.remove(&thread.id).unwrap_or_default();
        let free = self.phone_words.free(&thread.id, &draft);
        self.pending_composer_text = None;
        self.forget_pending_delete(cx);
        self.persist_thread(&previous, cx);
        self.clear_composer(window, cx);
        if !draft.is_empty() {
            self.fill_composer_draft(&draft, window, cx);
            self.phone_words.put(&thread.id, &draft, free);
        }
        self.chat.follow_latest();
        self.return_to_message_box(window, cx);
        self.refresh(cx);
        sent
    }

    fn project_command(
        &mut self,
        command: sovra_core::projects::ProjectCommand,
        cx: &mut Context<Self>,
    ) -> bool {
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command));
        if let Err(error) = sent {
            self.state.projects.adding = None;
            self.state.projects.notice = Some(format!("That did not work. {error}"));
            return false;
        }
        true
    }

    /// Shows one project's page.
    pub(crate) fn show_project(&mut self, id: &str, cx: &mut Context<Self>) {
        self.studio.reset_panel();
        self.state.projects.open = Some(id.to_owned());
        self.state.projects.notice = None;
        self.project_drop = None;
        let missing = self.state.projects.opened().is_some_and(|project| {
            project
                .chats
                .iter()
                .any(|chat| !self.state.threads.iter().any(|thread| thread.id == *chat))
        });
        if missing {
            // Older chats are not among the recent ones already here.
            self.project_command(
                sovra_core::projects::ProjectCommand::LoadChats { id: id.to_owned() },
                cx,
            );
        }
        self.select_tab(NavTab::Projects, cx);
    }

    pub(crate) fn open_project(&mut self, id: &str, cx: &mut Context<Self>) {
        self.projects_view
            .update(cx, crate::projects_view::ProjectsView::settle);
        self.show_project(id, cx);
        self.reveal_project_tools(cx);
    }

    pub(crate) fn open_project_board(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .state
            .projects
            .book
            .get(id)
            .is_some_and(sovra_core::projects::Project::is_active)
        {
            self.open_project(id, cx);
            self.projects_view
                .update(cx, |view, cx| view.board_now(id, cx));
        } else {
            self.select_tab(NavTab::Projects, cx);
        }
    }

    pub(crate) fn refresh_project_source(
        &mut self,
        id: String,
        path: std::path::PathBuf,
        from_chat: bool,
        cx: &mut Context<Self>,
    ) {
        self.project_drop = from_chat.then(|| id.clone());
        self.state.projects.notice = None;
        self.project_command(
            sovra_core::projects::ProjectCommand::RefreshSource { id, path },
            cx,
        );
        self.refresh(cx);
    }

    /// The project's page with **Add** already open.
    pub(crate) fn open_project_adding(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open_project(id, cx);
        self.projects_view
            .update(cx, |view, cx| view.add_now(id, cx));
    }

    pub(crate) fn close_project(&mut self, cx: &mut Context<Self>) {
        self.state.projects.open = None;
        self.state.projects.notice = None;
        self.studio.reset_panel();
        self.project_drop = None;
        self.forget_pending_delete(cx);
        self.refresh(cx);
    }

    /// "Put in a project" on a conversation: choose one, or name a new one.
    pub(crate) fn choose_project_for(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.projects.notice = None;
        self.projects_view.update(cx, |view, cx| {
            view.settle(cx);
            view.file_chat(session_id, window, cx);
        });
        self.history_overlay_open = false;
        self.select_tab(NavTab::Projects, cx);
    }

    /// A press on Projects. Pressed while it is showing it goes back to the
    /// list, and the first visit is ready for a name.
    fn press_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.active_tab == NavTab::Projects {
            self.close_project(cx);
        }
        // A preview left open may no longer match the project.
        self.state.projects.share = None;
        self.projects_view
            .update(cx, super::projects_view::ProjectsView::settle);
        if self.state.projects.loaded && self.state.projects.book.active().is_empty() {
            self.projects_view
                .update(cx, |view, cx| view.type_name(window, cx));
        }
    }

    /// An unqualified shortcut stays with the current project. Elsewhere,
    /// choose a project explicitly so a meeting cannot land in the wrong one.
    pub(crate) fn meetings_from_skill(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim().to_lowercase();
        let target = if name.is_empty() {
            self.state.chat_project().filter(|p| p.is_active())
        } else {
            let mut named = self
                .state
                .projects
                .book
                .all()
                .iter()
                .filter(|p| p.is_active() && p.name.to_lowercase() == name);
            named.next().filter(|_| named.next().is_none())
        };
        if let Some(id) = target.map(|p| p.id.clone()) {
            self.open_project(&id, cx);
            self.projects_view
                .update(cx, |view, cx| view.meetings_now(&id, cx));
        } else {
            self.state.projects.open = None;
            self.state.projects.notice = (!name.is_empty()).then(|| {
                "I couldn’t match that name to just one project. Choose the one you want."
                    .to_owned()
            });
            self.select_tab(NavTab::Projects, cx);
            self.projects_view
                .update(cx, crate::projects_view::ProjectsView::pick_meetings);
        }
    }

    /// `/projects`, with or without a name for a new one.
    pub(crate) fn projects_from_skill(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.projects.open = None;
        self.select_tab(NavTab::Projects, cx);
        self.projects_view.update(cx, |view, cx| {
            view.settle(cx);
            view.suggest_name(name.trim(), window, cx);
        });
    }

    /// Files are copied into the project and folders are read where they are.
    pub(crate) fn add_to_project(
        &mut self,
        id: &str,
        paths: Vec<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        self.state.projects.notice = None;
        self.state.projects.adding = Some(id.to_owned());
        self.project_command(
            sovra_core::projects::ProjectCommand::AddPaths {
                id: id.to_owned(),
                paths,
            },
            cx,
        );
        self.refresh(cx);
    }

    /// Files dropped on a chat: kept in its project when it has one, otherwise
    /// attached to the next message.
    pub(crate) fn drop_on_chat(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let project = self
            .state
            .chat_project()
            .filter(|project| project.is_active())
            .map(|project| project.id.clone());
        match project {
            Some(id) => {
                self.project_drop = Some(id.clone());
                self.add_to_project(&id, paths, cx);
            }
            None => self.add_files(paths, cx),
        }
    }

    /// Deleting a project asks once more; it can be restored afterwards.
    pub(crate) fn request_delete_project(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.confirm_delete(PendingDelete::project(id), cx) {
            return;
        }
        let here = self
            .state
            .chat_project()
            .is_some_and(|project| project.id == id);
        if !self.project_command(
            sovra_core::projects::ProjectCommand::Delete { id: id.to_owned() },
            cx,
        ) {
            self.refresh(cx);
            return;
        }
        if here {
            // Its chats are put away with it, the one on screen included.
            self.start_new_chat(window, cx);
        }
        self.close_project(cx);
        self.select_tab(NavTab::Projects, cx);
    }

    pub(crate) fn request_remove_project_thing(
        &mut self,
        id: &str,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        if self.confirm_delete(PendingDelete::project_thing(id, path), cx) {
            self.project_command(
                sovra_core::projects::ProjectCommand::RemoveSource {
                    id: id.to_owned(),
                    path: path.to_path_buf(),
                },
                cx,
            );
            self.refresh(cx);
        }
    }

    pub fn select_thread(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let previous = self.state.session_id.clone();
        self.forget_pending_delete(cx);
        if self.state.select_thread(session_id) {
            if let Some(id) = self
                .state
                .chat_project()
                .filter(|p| p.is_active())
                .map(|p| p.id.clone())
            {
                self.state.active_tab = NavTab::Projects;
                self.state.projects.open = Some(id);
                self.studio.reset_panel();
            }
            self.chat_model_picker = None;
            self.chat_group_picker = None;
            // Each conversation keeps its own unsent words.
            if previous != self.state.session_id {
                self.cancel_preparation(cx);
                self.keep_text_draft(&previous, cx);
                self.pending_composer_text = Some(
                    self.text_drafts
                        .remove(&self.state.session_id)
                        .unwrap_or_default(),
                );
            }
            self.persist_thread(&previous, cx);
            if let Some(command) = self.state.resume_ready_prompt() {
                let _ = cx.global::<RuntimeClient>().0.send(command);
                self.persist_active_thread(cx);
            }
            self.history_overlay_open = false;
            self.chat.follow_latest();
            self.prefetch_inline_media_images(cx);
        }
        self.refresh(cx);
    }

    /// The unsent text of a conversation that is not the open one.
    #[cfg(test)]
    pub(crate) fn draft_of(&self, session_id: &str) -> Option<&str> {
        self.text_drafts.get(session_id).map(String::as_str)
    }

    /// The unsent text of a conversation that was left has gone somewhere else.
    pub(crate) fn forget_draft_of(&mut self, session_id: &str) {
        self.text_drafts.remove(session_id);
        self.phone_words.forget(session_id);
        self.not_typed.remove(session_id);
    }

    /// Remembers the unsent text of `session_id` (the conversation being left).
    fn keep_text_draft(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if session_id == self.state.session_id {
            return;
        }
        // A draft restored for this conversation but not yet drawn is its text.
        let text = self
            .pending_composer_text
            .take()
            .unwrap_or_else(|| self.composer_input.read(cx).value().to_string());
        self.phone_words.changed(session_id, &text);
        if text.trim().is_empty() {
            self.text_drafts.remove(session_id);
        } else {
            self.text_drafts.insert(session_id.to_owned(), text);
        }
    }

    /// Deletes ask twice: the first click on a delete button only arms it (and
    /// returns `false`); a second click on the same button within a few seconds
    /// carries it out. Anything else in between disarms it.
    pub(crate) fn confirm_delete(&mut self, key: String, cx: &mut Context<Self>) -> bool {
        if PendingDelete::is(cx, &key) {
            self.forget_pending_delete(cx);
            return true;
        }
        cx.set_global(PendingDelete(Some(key)));
        self.delete_confirm_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DELETE_CONFIRM_WINDOW).await;
            let _ = this.update(cx, |shell, cx| {
                cx.set_global(PendingDelete(None));
                shell.delete_confirm_timer = None;
                shell.refresh(cx);
            });
        }));
        self.refresh(cx);
        false
    }

    pub(crate) fn forget_pending_delete(&mut self, cx: &mut Context<Self>) {
        self.delete_confirm_timer = None;
        if cx
            .try_global::<PendingDelete>()
            .is_some_and(|pending| pending.0.is_some())
        {
            cx.set_global(PendingDelete(None));
        }
    }

    /// The conversation's trash button: asks twice before deleting.
    pub fn request_delete_thread(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.confirm_delete(PendingDelete::thread(session_id), cx) {
            self.delete_thread(session_id, cx);
        }
    }

    /// A scheduled task's Delete button: asks twice before deleting.
    pub fn request_delete_schedule(&mut self, schedule_id: &str, cx: &mut Context<Self>) {
        if self.confirm_delete(PendingDelete::schedule(schedule_id), cx) {
            self.delete_schedule(schedule_id, cx);
        }
    }

    pub fn cancel_rename_thread(&mut self, cx: &mut Context<Self>) {
        self.state.cancel_rename_thread();
        self.refresh(cx);
    }

    /// Stop, from the message box. Stopping must not send what was waiting, but
    /// it must not lose it either: the waiting messages go back into the box.
    pub fn stop_generating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = self.state.queued_prompts.clone();
        let not_typed = self.state.waiting_not_typed();
        self.interrupt_active_session(cx);
        if waiting.is_empty() {
            return;
        }
        let typed = self.composer_input.read(cx).value().to_string();
        let mut parts = waiting;
        if !typed.trim().is_empty() {
            parts.push(typed);
        }
        self.fill_composer_draft(&parts.join("\n\n"), window, cx);
        self.put_not_typed(not_typed);
    }

    pub fn set_history_filter(&mut self, filter: ChatHistoryFilter, cx: &mut Context<Self>) {
        self.state.set_history_filter(filter);
        self.refresh(cx);
    }

    pub fn toggle_history_rail(&mut self, cx: &mut Context<Self>) {
        if self.history_compact {
            self.history_overlay_open = !self.history_overlay_open;
        } else {
            self.state.toggle_history_collapsed();
        }
        self.refresh(cx);
    }

    pub fn toggle_thread_pin(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(updated) = self.state.toggle_thread_pin(session_id) {
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::SaveChatThread {
                    thread: Box::new(updated),
                });
        }
        self.refresh(cx);
    }

    /// Move the keyboard into History search. Typed words then filter saved
    /// chats through the field's own change event, using the stored title.
    pub fn focus_history_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_search_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }

    pub fn begin_rename_thread(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(current_title) = self.state.begin_rename_thread(session_id) {
            self.rename_thread_input.update(cx, |input, cx| {
                input.set_value(current_title, window, cx);
            });
            // Ready to type: no extra click into the field.
            self.rename_thread_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        }
        self.refresh(cx);
    }

    pub fn commit_rename_thread(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let draft = self.rename_thread_input.read(cx).value().to_string();
        // Without a name there is nothing to save, and the old one must not be lost.
        if draft.trim().is_empty() {
            return;
        }
        if let Some(updated) = self.state.rename_thread(session_id, &draft) {
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::SaveChatThread {
                    thread: Box::new(updated),
                });
        }
        self.refresh(cx);
    }

    pub fn delete_thread(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.state.observe_time(wall_time());
        let owned = session_id.to_owned();
        self.forget_draft_of(&owned);
        if self.state.delete_thread(&owned) {
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::DeleteChatThread { session_id: owned });
        }
        self.refresh(cx);
    }

    pub fn regenerate_thread_title(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(thread) = self
            .state
            .threads
            .iter()
            .find(|t| t.id == session_id && t.is_active())
        else {
            return;
        };
        let prompt = thread
            .messages
            .iter()
            .find(|m| m.role == sovra_core::MessageRole::User && !m.text.trim().is_empty())
            .map_or_else(|| thread.title.clone(), |m| m.text.clone());
        let reply = thread
            .messages
            .iter()
            .find(|m| {
                m.role == sovra_core::MessageRole::Assistant
                    && !sovra_core::workflow_chat::is_workflow_line(m)
                    && !m.text.trim().is_empty()
            })
            .map_or_else(String::new, |m| m.text.clone());
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::GenerateChatTitle {
                session_id: session_id.to_owned(),
                prompt,
                reply,
            });
        self.refresh(cx);
    }

    pub fn toggle_schedule_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedule_form_open {
            self.schedule_form_open = false;
            self.refresh(cx);
        } else {
            self.open_schedule_form(window, cx);
        }
    }

    pub fn open_schedule_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedule_reset_on_open {
            for input in [
                &self.schedule_name_input,
                &self.schedule_cadence_input,
                &self.schedule_prompt_input,
            ] {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
            self.schedule_reset_on_open = false;
            self.schedule_error = None;
        }
        self.schedule_form_open = true;
        self.refresh(cx);
    }

    fn observe_schedule_save(&mut self, event: &sovra_core::ScheduleEvent) {
        match event {
            sovra_core::ScheduleEvent::Created { schedule } => {
                if self.schedule_pending.as_ref().is_some_and(|pending| {
                    pending.name == schedule.name
                        && pending.prompt == schedule.prompt
                        && pending
                            .cadence
                            .is_none_or(|cadence| same_timing(cadence, schedule.cadence))
                        && schedule.send.is_none()
                }) {
                    self.schedule_pending = None;
                    self.schedule_error = None;
                    self.schedule_form_open = false;
                    self.schedule_reset_on_open = true;
                    self.schedule_scroll.set_offset(gpui_kit::Point::default());
                }
            }
            sovra_core::ScheduleEvent::Error(message) => {
                self.schedule_error = Some(if self.schedule_pending.take().is_some() {
                    format!("It was not saved, and your task is still here. {message}")
                } else {
                    message.clone()
                });
                self.schedule_scroll.set_offset(gpui_kit::Point::default());
            }
            sovra_core::ScheduleEvent::Snapshot { .. }
            | sovra_core::ScheduleEvent::Fired { .. }
            | sovra_core::ScheduleEvent::RunRecorded { .. } => {}
        }
    }

    pub fn submit_new_schedule(&mut self, cx: &mut Context<Self>) {
        if self.schedule_pending.is_some() {
            return;
        }
        let name = self.schedule_name_input.read(cx).value().to_string();
        let cadence = self.schedule_cadence_input.read(cx).value().to_string();
        let prompt = self.schedule_prompt_input.read(cx).value().to_string();
        // Validate using domain rules without adding an unconfirmed task to the
        // workspace. Whether "today at 9" has passed depends on the computer's
        // time zone, which only the runtime reads: until it has said, check the
        // name and task here (a blank timing is always valid) and leave the
        // timing to the runtime, which refuses in plain words if it must.
        let zone = self.state.local_zone.clone();
        let expected = sovra_core::create_in_book(
            &mut sovra_core::ScheduleBook::default(),
            &name,
            if zone.is_some() { &cadence } else { "" },
            &prompt,
            None,
            wall_time(),
            &zone.clone().unwrap_or_else(sovra_core::LocalZone::utc),
        )
        .map(|item| PendingSchedule {
            name: item.name,
            prompt: item.prompt,
            cadence: zone.map(|_| item.cadence),
        });
        match expected {
            Ok(expected) => {
                if cx
                    .global::<RuntimeClient>()
                    .0
                    .send(Command::Schedule(ScheduleCommand::Create {
                        name,
                        cadence,
                        prompt,
                        send: None,
                    }))
                    .is_ok()
                {
                    self.schedule_error = None;
                    self.schedule_pending = Some(expected);
                } else {
                    self.schedule_error = Some(
                        "Sovra could not start saving. Your task is still here; try again.".into(),
                    );
                }
            }
            Err(error) => self.schedule_error = Some(error.to_string()),
        }
        if self.schedule_error.is_some() {
            self.schedule_scroll.set_offset(gpui_kit::Point::default());
        }
        self.refresh(cx);
    }

    pub fn delete_schedule(&mut self, schedule_id: &str, cx: &mut Context<Self>) {
        Self::send_schedule(
            ScheduleCommand::Delete {
                id: schedule_id.to_owned(),
            },
            cx,
        );
        self.state.delete_schedule(schedule_id);
        self.refresh(cx);
    }

    pub(crate) fn persist_active_thread(&self, cx: &mut Context<Self>) {
        self.persist_thread(&self.state.session_id, cx);
    }

    fn persist_thread(&self, session_id: &str, cx: &mut Context<Self>) {
        self.persist(session_id, cx, |thread| Command::SaveChatThread { thread });
    }

    fn persist(
        &self,
        session_id: &str,
        cx: &mut Context<Self>,
        save: impl FnOnce(Box<sovra_core::ChatThread>) -> Command,
    ) {
        if let Some(thread) = self
            .state
            .threads
            .iter()
            .find(|thread| thread.id == session_id && thread.is_active())
            && !thread.messages.is_empty()
        {
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(save(Box::new(thread.clone())));
        }
    }

    pub fn interrupt_active_session(&mut self, cx: &mut Context<Self>) {
        self.state.observe_time(wall_time());
        let session_id = self.state.session_id.clone();
        self.state.interrupt_generation();
        self.persist_active_thread(cx);
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::InterruptSession { session_id });
        self.refresh(cx);
    }

    pub fn handle_llm_setup_action(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            "open-openrouter-web" => {
                cx.open_url("https://openrouter.ai/keys");
            }
            "open-ollama-web" => {
                cx.open_url("https://ollama.com/download");
            }
            "provider-keys" => {
                self.select_tab(NavTab::Models, cx);
                self.models.update(cx, |models, cx| {
                    models.connections_open = true;
                    cx.notify();
                });
            }
            "openrouter-key" => {
                self.models.update(cx, |models, _| models.setup_flow = true);
                self.present_connections(
                    Some(sovra_core::CatalogueKind::OnlineAi),
                    false,
                    window,
                    cx,
                );
            }
            "selected-key" => {
                let opened = self.models.update(cx, |models, cx| {
                    if models.prepare_selected_connection(window, cx) {
                        models.setup_flow = true;
                        true
                    } else {
                        false
                    }
                });
                if opened {
                    self.present_connections(None, true, window, cx);
                } else {
                    self.select_tab(NavTab::Models, cx);
                }
            }
            "recommended-models" => {
                self.select_tab(NavTab::Models, cx);
                self.models.update(cx, |models, cx| {
                    models.open_model_home(cx);
                });
            }
            "start-tour" => {
                self.start_system_tour(cx);
                return;
            }
            "ollama" => {
                self.show_local_ai(window, cx);
            }
            "other-ways" => {
                self.models.update(cx, |models, _| models.setup_flow = true);
                self.present_connections(None, false, window, cx);
            }
            "openai-url" => {
                self.models.update(cx, |models, _| models.setup_flow = true);
                self.present_connections(
                    Some(sovra_core::CatalogueKind::CompatibleService),
                    false,
                    window,
                    cx,
                );
            }
            "choose-model" => {
                self.select_tab(NavTab::Models, cx);
                self.models.update(cx, |models, cx| {
                    models.open_model_catalog(cx);
                });
            }
            _ => {
                self.select_tab(NavTab::Settings, cx);
            }
        }
        self.refresh(cx);
    }

    fn apply_tour_step_view(&mut self, step: sovra_core::TourStep, cx: &mut Context<Self>) {
        self.select_tab(step.target_tab(), cx);
        if step == sovra_core::TourStep::PrivacyAndSecurity {
            self.models.update(cx, |models, cx| {
                models.security_open = true;
                models.remote_only = false;
                models.closing_open = false;
                cx.notify();
            });
        }
    }

    pub fn start_system_tour(&mut self, cx: &mut Context<Self>) {
        let step = self.state.start_tour();
        self.apply_tour_step_view(step, cx);
    }

    pub(crate) fn jump_to_system_tour_step(
        &mut self,
        step: sovra_core::TourStep,
        cx: &mut Context<Self>,
    ) {
        self.state.jump_to_tour_step(step);
        self.apply_tour_step_view(step, cx);
    }

    pub fn next_system_tour_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.state.next_tour_step() {
            self.apply_tour_step_view(next, cx);
        } else {
            let _ = cx.global::<RuntimeClient>().0.send(Command::Models(
                sovra_core::models::ModelCommand::SetOnboardingCompleted { completed: true },
            ));
            self.select_tab(NavTab::Chat, cx);
            self.return_to_message_box(window, cx);
        }
    }

    pub fn prev_system_tour_step(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.state.prev_tour_step() {
            self.apply_tour_step_view(prev, cx);
        }
    }

    pub fn end_system_tour(&mut self, cx: &mut Context<Self>) {
        self.state.end_tour();
        let _ = cx.global::<RuntimeClient>().0.send(Command::Models(
            sovra_core::models::ModelCommand::SetOnboardingCompleted { completed: true },
        ));
        self.refresh(cx);
    }

    /// The person's Web search switch, as far as their settings have been read.
    pub(crate) fn web_lookups(&self, cx: &App) -> sovra_core::WebLookups {
        let models = &self.models.read(cx).state;
        if models.loaded {
            sovra_core::WebLookups::from_switch(
                models.preferences.agent_settings.web_search_enabled,
            )
        } else {
            sovra_core::WebLookups::NotKnownYet
        }
    }

    /// The same switch as **Web search** in Settings, from a task that waits for it.
    pub(crate) fn turn_on_web_search(&mut self, cx: &mut Context<Self>) {
        self.models.update(cx, |models, cx| {
            let mut settings = models.state.preferences.agent_settings.clone();
            settings.web_search_enabled = true;
            models.save_agent_settings(settings, cx);
        });
        self.refresh(cx);
    }

    pub fn toggle_schedule(&mut self, schedule_id: &str, cx: &mut Context<Self>) {
        self.state.toggle_schedule(schedule_id);
        let paused = self
            .state
            .schedules
            .iter()
            .find(|item| item.id == schedule_id)
            .is_some_and(|item| item.status == ScheduleStatus::Paused);
        Self::send_schedule(
            if paused {
                ScheduleCommand::Pause {
                    id: schedule_id.to_owned(),
                }
            } else {
                ScheduleCommand::Resume {
                    id: schedule_id.to_owned(),
                }
            },
            cx,
        );
        self.refresh(cx);
    }

    pub fn run_schedule_in_chat(
        &mut self,
        schedule_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.observe_time(wall_time());
        // A second press must say why nothing new happens, on the page the
        // person is looking at.
        if self.state.schedule_is_running(schedule_id) {
            self.schedule_error = Some("That task is already running.".to_owned());
            self.schedule_scroll.set_offset(gpui_kit::Point::default());
            self.refresh(cx);
            return;
        }
        self.schedule_error = None;
        let item = (self.state.schedules.iter()).find(|item| item.id == schedule_id);
        if item.is_some_and(|item| self.state.task_runs_in(item) != TaskChat::Open) {
            // Every chat keeps what was typed in it, and the task gets one of its own.
            let left = self.state.session_id.clone();
            let open = |state: &mut WorkspaceState| state.open_chat_of_task(schedule_id);
            self.begin_chat(open, window, cx);
            if self.text_drafts.contains_key(&left) {
                self.left_for_a_task = Some(left);
            }
        }
        if let Some(dispatched) = self.state.trigger_schedule(schedule_id) {
            self.dispatch_runtime_prompt(&dispatched, cx);
            self.persist_active_thread(cx);
            Self::send_schedule(
                ScheduleCommand::RunNow {
                    id: schedule_id.to_owned(),
                    session_id: Some(self.state.session_id.clone()),
                },
                cx,
            );
        }
        // A busy chat keeps the task's prompt waiting; the scheduler is told
        // when it goes out (`report_started_schedule_runs`).
        self.refresh(cx);
    }

    /// Tells the scheduler about task runs that waited in a busy chat and whose
    /// prompt has just been sent, so each has a record that can be finished.
    fn report_started_schedule_runs(&mut self, cx: &mut Context<Self>) {
        for (id, session_id) in self.state.take_started_schedule_runs() {
            Self::send_schedule(
                ScheduleCommand::RunNow {
                    id,
                    session_id: Some(session_id),
                },
                cx,
            );
        }
    }

    pub fn set_schedule_timeline_range(&mut self, range: TimelineRange, cx: &mut Context<Self>) {
        self.schedule_timeline_range = range;
        self.refresh(cx);
    }

    fn send_schedule(command: ScheduleCommand, cx: &mut Context<Self>) {
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Schedule(command));
    }

    fn dispatch_runtime_prompt(&self, prompt: &str, cx: &mut Context<Self>) {
        if let Some(service_id) = self
            .state
            .messages
            .iter()
            .flat_map(|message| &message.widgets)
            .find_map(|widget| match widget {
                sovra_core::AgUiWidget::RaspberryPi { service_id, .. } => Some(service_id),
                _ => None,
            })
        {
            let _ = cx.global::<RuntimeClient>().0.send(Command::Mcp(
                sovra_core::mcp::McpCommand::SelectRaspberryPi {
                    session_id: self.state.session_id.clone(),
                    service_id: service_id.clone(),
                },
            ));
        }
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(self.state.prompt_command(prompt));
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            crate::workflow_panel::redraws::note(crate::workflow_panel::redraws::Built::Window);
            crate::page_costs::built("window");
        }
        self.sync_studio(cx);
        self.continue_helper_setup(window, cx);
        self.announce_open_chat(cx);
        self.state.workflow_beside = self.workflow_beside(cx);
        self.list_for_plan_cards(cx);
        self.follow_builds(cx);
        if let Some(text) = self.pending_composer_text.take() {
            let end = text.len();
            self.skill_menu = crate::skill_menu::MenuState::default();
            self.composer_input.update(cx, |input, cx| {
                input.set_value(text, window, cx);
                input.set_selected_range(end..end, cx);
            });
            self.annotate_skill(window, cx);
        }
        let compact = Self::sidebar_rail(window);
        // A native page covers anything Sovra draws over it.
        let uncovered = !(self.state.route != ScreenRoute::MainWorkspace
            || self.media_lightbox.is_some()
            || self.notifications_ui.open
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
            || (self.history_compact && self.history_overlay_open));
        self.sync_screen(uncovered, cx);
        let in_code = uncovered && self.state.active_tab == NavTab::Code;
        self.code_view
            .update(cx, |code, cx| code.uncover_live(in_code, cx));
        if let Some((_, workspace)) = &self.plugins.workspace {
            let visible = !(self.state.route != ScreenRoute::MainWorkspace
                || self.state.active_tab != NavTab::Plugins
                || self.plugins.workspace_confirmation_open()
                || self.media_lightbox.is_some()
                // A native page covers anything Sovra draws over it.
                || self.notifications_ui.open
                || window.has_active_dialog(cx)
                || window.has_active_sheet(cx)
                || (self.history_compact && self.history_overlay_open));
            workspace.update(cx, |workspace, _| workspace.set_visible(visible));
        }
        self.side.fit(
            design::WidthClass::of_window(window),
            design::has_room_beside_a_whole_chat(window, cx),
        );
        self.nav_keys.follow(self.state.active_tab, window);
        self.drawer_keys.follow(self.state.active_tab, window);
        self.short_window = design::is_short_window(window);
        self.fit_message_box(cx);
        self.read_aloud = window.is_a11y_active();
        self.window_rems = design::window_room(window);
        self.before_message_box = self.composer_area.is_focused(window);
        if self.history_compact != compact {
            self.history_compact = compact;
            self.history_overlay_open = false;
        }
        let theme = cx.theme();
        let muted_foreground = theme.muted_foreground;
        let t = design::tokens(cx);
        self.sync_window_title(window);
        self.sync_chrome_placeholders(window, cx);
        self.begin_side_pane();
        if let Some(field) = self.pending_focus_auth_field.take()
            && self.state.route == ScreenRoute::Login
            && !self.advanced_signin_open
        {
            self.pending_focus_login = false;
            match field {
                sovra_core::auth::AuthField::FullName => self
                    .login_name_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx),
                sovra_core::auth::AuthField::Email => self
                    .login_email_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx),
                sovra_core::auth::AuthField::Password => self
                    .login_password_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx),
                sovra_core::auth::AuthField::General => {}
            }
        } else if self.state.route == ScreenRoute::Login
            && !self.advanced_signin_open
            && std::mem::take(&mut self.pending_focus_login)
        {
            self.focus_login_primary(window, cx);
        }
        if self.state.route == ScreenRoute::Unlock
            && std::mem::take(&mut self.unlock.pending_focus_passphrase)
        {
            self.unlock.focus_passphrase(window, cx);
        }
        let in_workspace = self.state.route == ScreenRoute::MainWorkspace
            && self.state.vault.pending_recovery_key.is_none()
            && !self.vault_enabling_from_setup;
        let body_view = self.render_body(cx);
        self.follow_side_pane(window, cx);
        let crash = &self.state.github.bug_reports;
        let actions = in_workspace.then_some(crash).and_then(|crash| {
            crash
                .pending
                .as_ref()
                .filter(|_| {
                    matches!(
                        crash.banner,
                        BugReportBanner::Review | BugReportBanner::Sending
                    )
                })
                .map(|report| {
                    let primary = if crash.banner == BugReportBanner::Sending {
                        design::button("crash-report-sending", "Checking GitHub…", cx)
                            .disabled(true)
                    } else if matches!(
                        self.state.github.state,
                        sovra_core::github::GitHubState::Connected(_)
                    ) && report.fingerprint().is_some()
                        && crash.notice.is_none()
                    {
                        let report = report.clone();
                        design::button("crash-report-post", "Post public crash report", cx)
                            .on_click(move |_, _, cx| {
                                if !crate::remote_control_view::is_remote_input(cx) {
                                    let _ = cx.global::<RuntimeClient>().0.send(Command::GitHub(
                                        sovra_core::github::GitHubCommand::PostBugReport(
                                            report.clone(),
                                        ),
                                    ));
                                }
                            })
                    } else {
                        let draft = report.draft_url();
                        design::button("crash-report-review", "Review saved crash on GitHub", cx)
                            .on_click(move |_, _, cx| {
                                if !crate::remote_control_view::is_remote_input(cx) {
                                    cx.open_url(&draft);
                                }
                            })
                    };
                    (primary, "Discard saved crash")
                })
                .or_else(|| {
                    let url = (crash.banner == BugReportBanner::Posted)
                        .then(|| crash.issue_url())
                        .flatten()?;
                    let button =
                        design::button("crash-report-result", "View crash report on GitHub", cx)
                            .on_click(move |_, _, cx| {
                                if !crate::remote_control_view::is_remote_input(cx) {
                                    cx.open_url(&url);
                                }
                            });
                    Some((button, "Hide crash report"))
                })
        });
        let crash_notice = actions.map(|(primary, dismiss)| {
            h_flex()
                .w_full()
                .flex_shrink_0()
                .flex_wrap()
                .justify_end()
                .gap(t.space.small)
                .p(t.space.small)
                .sovra_surface(Surface::Chrome, cx)
                .child(primary)
                .child(
                    design::button("crash-report-discard", dismiss, cx).on_click(|_, _, cx| {
                        if !crate::remote_control_view::is_remote_input(cx) {
                            let _ = cx.global::<RuntimeClient>().0.send(Command::GitHub(
                                sovra_core::github::GitHubCommand::DiscardBugReport,
                            ));
                        }
                    }),
                )
        });
        let title_bar = (Self::app_owns_titlebar(window)
            || self.state.development.enabled
            || (in_workspace && self.state.remote_control.generation.is_some()))
        .then(|| self.render_title_bar(window, cx));
        // Linux windows framed by the system have no bar of ours: the bell and the
        // update pill move to the bottom right instead, so they are always there.
        let has_bottom_status_controls = title_bar.is_none() && in_workspace;
        let status_bell = has_bottom_status_controls.then(|| {
            let pill = crate::notifications_view::update_pill(self, cx);
            let bell =
                crate::notifications_view::bell(self, gpui_kit::Anchor::BottomRight, false, cx);
            pill.into_iter().chain(std::iter::once(bell))
        });
        v_flex()
            .id("sovra-shell")
            // What a screen reader says when the keyboard is on the page itself.
            .role(Role::Group)
            .aria_label(self.state.active_tab.label())
            .track_focus(&self.focus_handle)
            .tab_stop(false)
            .capture_any_mouse_down(cx.listener(|shell, _, _, _| shell.keyboard.mouse_pressed()))
            .capture_key_up(cx.listener(|shell, _, _, _| shell.keyboard.key_let_go()))
            .size_full()
            // After a key press the interface library treats nothing as under
            // the pointer until the mouse moves, and a file dragged in from
            // another program does not count as moving. Saying where the
            // pointer is lets a file dropped straight after typing land.
            .on_drag_move::<gpui_kit::ExternalPaths>(|event, window, cx| {
                if window.last_input_was_keyboard() {
                    let position = event.event.position;
                    window.defer(cx, move |window, cx| {
                        let _ = window.dispatch_event(
                            gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                                position,
                                pressed_button: Some(gpui_kit::MouseButton::Left),
                                modifiers: gpui_kit::Modifiers::default(),
                            }),
                            cx,
                        );
                    });
                }
            })
            .sovra_surface(Surface::Canvas, cx)
            .sovra_text(TextRole::Body, cx)
            .child(crate::app_menu::wheel_zoom())
            .children(title_bar)
            .children(
                in_workspace
                    .then(|| crate::projects_view::recording_banner(self, cx))
                    .flatten(),
            )
            .children(crash_notice)
            .child(body_view)
            .child(
                h_flex()
                    .w_full()
                    .h(t.layout.status_height)
                    .flex_shrink_0()
                    .overflow_hidden()
                    .px(t.space.small)
                    .justify_between()
                    .items_center()
                    .sovra_surface(Surface::Chrome, cx)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(muted_foreground)
                    // The installed version, quietly bottom left, for "which version do I have?".
                    // Plain drawn text with no accessible label: labelled elements are what a
                    // phone reads, and its saved readouts must not change with every release.
                    // It yields width on a narrow window so the bell stays on screen.
                    .child(
                        div()
                            .id("status-version")
                            .test_support()
                            .min_w_0()
                            .flex_shrink(1.)
                            .truncate()
                            .px(t.space.small)
                            .child(env!("CARGO_PKG_VERSION")),
                    )
                    // What the open Code project has used, as OpenCode's status shows.
                    .children(
                        in_workspace
                            .then(|| self.code_usage(cx))
                            .flatten()
                            .map(|usage| {
                                div()
                                    .id("status-usage")
                                    .test_support()
                                    .role(Role::Status)
                                    .aria_label(format!("Used so far: {usage}"))
                                    .min_w_0()
                                    .truncate()
                                    .child(usage)
                            }),
                    )
                    // Keep the model label short so notification controls remain visible
                    // beside it at large text sizes.
                    .child({
                        let model = self.status_model(cx);
                        let foreground = cx.theme().foreground;
                        let connection = match &self.state.runtime_status {
                            RuntimeStatus::Starting => Some("Connecting…"),
                            RuntimeStatus::Ready { .. } => None,
                            RuntimeStatus::Stopped => Some("Disconnected"),
                        };
                        let controls = h_flex().min_w_0();
                        let controls = if has_bottom_status_controls {
                            controls.relative().left(-t.space.medium)
                        } else {
                            controls
                        };
                        controls
                            .items_center()
                            .justify_end()
                            .gap(t.space.small)
                            .children(
                                connection.map(|label| div().min_w_0().truncate().child(label)),
                            )
                            .children(status_bell.into_iter().flatten().map(|item| {
                                // The pill and the bell stay whole. The model name
                                // beside them is what gives up width.
                                div().flex_shrink_0().child(item)
                            }))
                            .children(in_workspace.then(|| {
                                div()
                                    .id("status-model")
                                    .test_support()
                                    .min_w_0()
                                    .flex_shrink(1.)
                                    .truncate()
                                    .role(Role::Button)
                                    .aria_label(model.clone())
                                    .tooltip(|window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            "Change the model",
                                        )
                                        .build(window, cx)
                                    })
                                    .cursor_pointer()
                                    .min_w_0()
                                    .max_w(t.layout.status_model_width)
                                    .truncate()
                                    .rounded(t.radius.small)
                                    .px(t.space.small)
                                    .hover(move |style| style.text_color(foreground))
                                    .on_click(cx.listener(|shell, _, _, cx| {
                                        shell.choose_status_model(cx);
                                    }))
                                    .child(model)
                            }))
                    }),
            )
    }
}

impl Shell {
    /// The open Code project's tokens, cost and context use while the Code tab shows it.
    fn code_usage(&self, cx: &App) -> Option<String> {
        let code = &self.state.code;
        (self.state.active_tab == NavTab::Code && !self.code_view.read(cx).showing_start())
            .then_some(code.active.as_ref())
            .flatten()
            .and_then(|id| code.transcripts.get(id))
            .and_then(|transcript| transcript.usage.summary())
    }

    /// The open Code project's own model while the Code tab shows that project. On
    /// the Start page a request is not going to it, so its model is not the one used.
    fn code_project_model(&self, cx: &App) -> Option<&sovra_core::models::ModelKey> {
        let code = &self.state.code;
        (self.state.active_tab == NavTab::Code && !self.code_view.read(cx).showing_start())
            .then_some(code.active.as_ref())
            .flatten()
            .and_then(|id| code.sessions.iter().find(|session| &session.id == id))
            .and_then(|session| session.model.as_ref())
    }

    /// The model the status bar names: the Code project's own model while the Code tab
    /// is open and the project has one, otherwise the chat model.
    fn status_model(&self, cx: &App) -> String {
        let project_model = self
            .code_project_model(cx)
            .map(|model| model.model_id.clone());
        project_model.unwrap_or_else(|| {
            self.state
                .routing
                .global_model
                .as_ref()
                .map_or("Sovra".to_owned(), |model| model.model_id.clone())
        })
    }

    /// Whether the app must draw the title bar itself. macOS and Windows hand the
    /// titlebar to the app; on Linux the window manager frames the window unless it
    /// granted client-side decorations, and a second, empty bar under the system one
    /// only wastes height.
    fn app_owns_titlebar(window: &Window) -> bool {
        #[cfg(target_os = "linux")]
        {
            matches!(
                window.window_decorations(),
                gpui_kit::Decorations::Client { .. }
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = window;
            true
        }
    }

    fn sync_window_title(&mut self, window: &mut Window) {
        let title = sovra_core::window_title(
            self.state.route,
            self.state.active_tab,
            crate::WINDOW_BRAND,
            &self.state.language,
            crate::code_view::waiting_for_you(&self.state.code.board),
        );
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }

    fn sync_chrome_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = design::chrome(cx, ChromeKey::ChatComposerPlaceholder);
        self.composer_input.update(cx, |input, cx| {
            if input.presentation().placeholder().as_ref() != composer {
                input.set_placeholder(composer, window, cx);
            }
        });
        let name = design::chrome(cx, ChromeKey::LoginNamePlaceholder);
        self.login_name_input.update(cx, |input, cx| {
            if input.presentation().placeholder().as_ref() != name {
                input.set_placeholder(name, window, cx);
            }
        });
        let email = design::chrome(cx, ChromeKey::LoginEmailPlaceholder);
        self.login_email_input.update(cx, |input, cx| {
            if input.presentation().placeholder().as_ref() != email {
                input.set_placeholder(email, window, cx);
            }
        });
        let password = design::chrome(cx, ChromeKey::LoginPasswordPlaceholder);
        self.login_password_input.update(cx, |input, cx| {
            if input.presentation().placeholder().as_ref() != password {
                input.set_placeholder(password, window, cx);
            }
        });
    }

    /// A drag strip in the chrome colour that names the open page, centred so it
    /// clears the macOS traffic lights and the Windows/Linux window controls alike.
    fn render_title_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let in_workspace = self.state.route == ScreenRoute::MainWorkspace
            && self.state.vault.pending_recovery_key.is_none();
        let page = match self.state.route {
            ScreenRoute::Unlock | ScreenRoute::Login => crate::WINDOW_BRAND,
            ScreenRoute::MainWorkspace => self.state.active_tab.label_in(&self.state.language),
        };
        let muted_foreground = cx.theme().muted_foreground;
        let title = div()
            .id("title-bar-page")
            .test_support()
            .w_full()
            .min_w_0()
            .text_center()
            .truncate()
            .sovra_text(TextRole::Caption, cx)
            .text_color(muted_foreground);
        // Only label the combined title. Paired phones already receive the page
        // separately and treat extra labels as additional content.
        let title = if self.state.development.enabled
            && let Some(session) = crate::development_launch::session_name(cx)
        {
            let label = format!("{page} · {session}");
            title.aria_label(label.clone()).child(label)
        } else {
            title.child(page)
        };
        // Both badges and the bell must fit a narrow window, also with large text.
        let narrow = design::WidthClass::of_window(window) == design::WidthClass::Compact;
        TitleBar::new()
            // Linux, where Sovra draws this button itself: the same question as the
            // system's own close button.
            .on_close_window(|_, window, cx| crate::window_host::request_close(window, cx))
            .sovra_surface(Surface::Chrome, cx)
            // Its tone tells it apart from the page, so it needs no line.
            .border_color(design::unseen())
            // The kit sizes the drag strip from its children's intrinsic widths.
            // Lay out the text only after the buttons have taken their space.
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(v_flex().absolute().inset_0().justify_center().child(title)),
            )
            .children(
                (in_workspace && self.state.remote_control.generation.is_some()).then(|| {
                    let label = if narrow {
                        "Phone on"
                    } else {
                        "Phone control on"
                    };
                    design::title_button("remote-control-badge", label, cx)
                        .accessibility_label("Phone control is on. Open phone controls")
                        .on_click(cx.listener(|shell, _, _, cx| shell.open_remote_control(cx)))
                }),
            )
            .children(
                self.state
                    .development
                    .enabled
                    .then(|| crate::development_launch::badge(narrow, cx)),
            )
            .children(
                in_workspace
                    .then(|| crate::notifications_view::update_pill(self, cx))
                    .flatten(),
            )
            // Far right, where people look for it in other apps.
            .children(in_workspace.then(|| {
                crate::notifications_view::bell(self, gpui_kit::Anchor::TopRight, true, cx)
            }))
    }

    /// The shell is the window's root, so it alone sizes top-level panes from the
    /// window; nested views measure their own container with `design::width_probe`.
    /// Order of yielding: inspector undocks first (below Large), then the sidebar
    /// becomes an icon rail with an overlay (below Expanded).
    fn sidebar_rail(window: &Window) -> bool {
        design::WidthClass::of_window(window) < design::WidthClass::Expanded
    }

    fn ensure_turn_ticker(&mut self, cx: &mut Context<Self>) {
        if !self.state.is_generating {
            self.turn_ticker = None;
            return;
        }
        if self.turn_ticker.is_some() {
            return;
        }
        self.turn_ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let running = this.update(cx, |shell, cx| {
                    if shell.state.is_generating {
                        shell.refresh_transcript(cx);
                    } else {
                        // Free the slot now: a turn that starts before the next
                        // render must get a ticker of its own.
                        shell.turn_ticker = None;
                    }
                    shell.state.is_generating
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn render_vault_setup_progress(cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        v_flex()
            .id("vault-setup-screen")
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .overflow_y_scroll()
            .p(t.space.large)
            .child(
                v_flex()
                    .id("vault-setup-progress")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Setting up your local encryption…")
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .my_auto()
                    .max_w(t.layout.dialog_width)
                    .sovra_surface(Surface::Glass, cx)
                    .items_center()
                    .gap(t.space.small)
                    .p(t.space.large)
                    .child(
                        gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Lock)
                            .size(t.layout.icon_medium)
                            .text_color(cx.theme().link),
                    )
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Setting up your local encryption…"),
                    )
                    .child(
                        div()
                            .sovra_text(TextRole::Body, cx)
                            .text_color(t.text_secondary)
                            .child(design::paragraph(
                                "Encrypting your saved data on this computer. This takes just a moment.",
                            )),
                    ),
            )
    }

    fn render_body(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        self.ensure_turn_ticker(cx);
        // Count from the same phases the Connections page paints, including MCP
        // and AI links that workspace state does not store.
        let connections_summary = self.models.read(cx).connection_nav_summary();
        if let Some(recovery_key) = self.state.vault.pending_recovery_key.clone() {
            return render_recovery_key_modal(
                &recovery_key,
                self.unlock.recovery_saved_checked,
                self.unlock.recovery_copied,
                cx,
            )
            .into_any_element();
        }
        if self.vault_enabling_from_setup {
            return Self::render_vault_setup_progress(cx).into_any_element();
        }
        match self.state.route {
            ScreenRoute::Unlock => {
                render_unlock_screen(&self.unlock, &self.state.vault.clone(), cx).into_any_element()
            }
            ScreenRoute::Login if self.advanced_signin_open => {
                let return_to_workspace =
                    self.advanced_signin_return_workspace && self.state.auth.is_signed_in();
                let back_label = if return_to_workspace {
                    "Back to Sovra"
                } else {
                    "Back to local sign-in"
                };
                v_flex()
                    .id("advanced-sign-in-screen")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .items_center()
                    .p(t.space.large)
                    .gap(t.space.medium)
                    .child(
                        design::button("advanced-back", back_label, cx).on_click(cx.listener(
                            move |shell, _, _, cx| {
                                let _ = cx.global::<RuntimeClient>().0.send(Command::Auth(
                                    sovra_core::AuthCommand::CancelAdvancedSignIn,
                                ));
                                shell.advanced_signin_open = false;
                                let go_workspace = shell.advanced_signin_return_workspace
                                    && shell.state.auth.is_signed_in();
                                shell.advanced_signin_return_workspace = false;
                                if go_workspace {
                                    shell.state.route = ScreenRoute::MainWorkspace;
                                }
                                shell.refresh(cx);
                            },
                        )),
                    )
                    .child(self.advanced_signin.clone())
                    .into_any_element()
            }
            ScreenRoute::Login => render_login_screen(
                &LoginInputs {
                    name: &self.login_name_input,
                    add_password: self.login_add_password,
                    email: &self.login_email_input,
                    password: &self.login_password_input,
                    confirm_password: &self.login_confirm_password_input,
                    encrypt_enabled: self.login_encrypt_enabled,
                    encrypt_unlock_mode: self.login_encrypt_unlock_mode,
                    encrypt_passphrase: &self.login_encrypt_passphrase_input,
                    encrypt_confirm: &self.login_encrypt_confirm_input,
                },
                &self.state.auth.clone(),
                &self.state.vault.clone(),
                self.state.auth.creating_account(self.login_create_account),
                cx,
            )
            .into_any_element(),
            ScreenRoute::MainWorkspace => {
                // One pane at most sits beside the chat; `side_pane.rs` says which and how.
                // Before the page: a project's tools make room for it.
                let pane = self.side_pane(cx);
                let center = match self.state.active_tab {
                    NavTab::Models | NavTab::Settings | NavTab::Connections | NavTab::Groups => {
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.models.clone())
                            .into_any_element()
                    }
                    // The workspace row centers its children. Without a full height the
                    // Code page is only as tall as its text and a picture in it is
                    // clipped off both ends. Chat already takes the full height.
                    NavTab::Code => div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .overflow_hidden()
                        .child(self.code_view.clone())
                        .into_any_element(),
                    NavTab::Projects => self.render_studio(cx),
                    NavTab::Training => self.training_view.clone().into_any_element(),
                    NavTab::Schedules => render_schedules_view(
                        &self.state,
                        &crate::schedules_view::ScheduleForm {
                            name: &self.schedule_name_input,
                            cadence: &self.schedule_cadence_input,
                            prompt: &self.schedule_prompt_input,
                            open: self.schedule_form_open,
                            status: if self.schedule_pending.is_some() {
                                crate::schedules_view::ScheduleFormStatus::Saving
                            } else if !self.schedule_reset_on_open
                                && [
                                    &self.schedule_name_input,
                                    &self.schedule_cadence_input,
                                    &self.schedule_prompt_input,
                                ]
                                .iter()
                                .any(|input| !input.read(cx).value().is_empty())
                            {
                                crate::schedules_view::ScheduleFormStatus::Draft
                            } else {
                                crate::schedules_view::ScheduleFormStatus::Empty
                            },
                            page: crate::near_rows::Page {
                                scroll: &self.schedule_scroll,
                                read_aloud: self.read_aloud,
                                stays: None,
                            },
                            rows: &self.schedule_rows,
                            error: self.schedule_error.as_deref(),
                            compact: self.history_compact,
                            range: self.schedule_timeline_range,
                            can_share: self
                                .groups(cx)
                                .my_role()
                                .is_some_and(sovra_core::group::Role::writes),
                            web: self.web_lookups(cx),
                        },
                        cx,
                    )
                    .into_any_element(),
                    NavTab::Chat => h_flex()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .overflow_hidden()
                        .child(self.chat_pane(cx))
                        .into_any_element(),
                    NavTab::Knowledge => {
                        render_knowledge_view(self, self.history_compact, cx).into_any_element()
                    }
                    NavTab::Skills => crate::skill_library::render(self, cx).into_any_element(),
                    NavTab::Workflows => crate::workflows_view::render(self, cx).into_any_element(),
                    NavTab::Plugins => crate::plugin_browser::page(self, cx).into_any_element(),
                    NavTab::Team => div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.team_view.clone())
                        .into_any_element(),
                    NavTab::Artifacts => {
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .gap(t.space.small)
                                    .p(t.space.small)
                                    .child(
                                        design::button("saved-work-artifacts", "Library", cx)
                                            .selected(self.saved_page == SavedPage::Work)
                                            .toggled(self.saved_page == SavedPage::Work)
                                            .on_click(cx.listener(|shell, _, _, cx| {
                                                shell.saved_page = SavedPage::Work;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        // Decisions comes first among the company records. The
                                        // label stays short so the row never wraps in a small window.
                                        design::button("saved-work-decisions", "Records", cx)
                                            .selected(self.saved_page != SavedPage::Work)
                                            .toggled(self.saved_page != SavedPage::Work)
                                            .on_click(cx.listener(|shell, _, _, cx| {
                                                shell.open_decisions(cx);
                                            })),
                                    ),
                            )
                            .child(div().flex_1().min_w_0().min_h_0().child(
                                match self.saved_page {
                                    SavedPage::Work => {
                                        self.artifacts_view.clone().into_any_element()
                                    }
                                    SavedPage::Decisions => {
                                        self.decisions_view.clone().into_any_element()
                                    }
                                    SavedPage::Records => {
                                        self.records_view.clone().into_any_element()
                                    }
                                },
                            ))
                            .into_any_element()
                    }
                };

                // The Allow cards sit above the page only, so the sidebar keeps its
                // full height and every page stays one click away while they wait.
                let github_approval = crate::github_card::render_approvals(&self.state.github, cx);
                let notebooklm_approval =
                    crate::notebooklm_card::render_approvals(&self.state.notebooklm, cx);
                let center = if github_approval.is_some() || notebooklm_approval.is_some() {
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .children(github_approval)
                        .children(notebooklm_approval)
                        .child(h_flex().flex_1().min_h_0().w_full().child(center))
                        .into_any_element()
                } else {
                    center
                };
                let sidebar_collapsed = self.history_compact || self.state.history_collapsed;
                let mut body = h_flex()
                    .id("sovra-main-workspace")
                    .test_support()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden();
                if self.state.active_tab == NavTab::Knowledge && self.knowledge_map.open {
                    return body
                        .child(center)
                        .children(crate::media_lightbox::render(self, cx))
                        .into_any_element();
                }
                if design::is_rtl(cx) {
                    body = body.flex_row_reverse();
                }
                let center = if self.side.chat_keeps_its_width() {
                    h_flex()
                        .flex_1()
                        .min_w(t.layout.reading_width)
                        .min_h_0()
                        .h_full()
                        .child(center)
                        .into_any_element()
                } else {
                    center
                };
                // What a pane covers is not drawn. Under it, it would still take the
                // Tab key and be read out, though nobody can see it.
                let uncovered = !self.side.covers_chat();
                let drawer = uncovered && self.history_compact && self.history_overlay_open;
                body = body
                    .children(uncovered.then(|| {
                        drawn_when_told(
                            &self.sidebar,
                            crate::sidebar::Sidebar::area(sidebar_collapsed, cx),
                            self.read_aloud,
                        )
                    }))
                    .children(uncovered.then_some(center))
                    // Pressing anywhere beside the drawer puts it away. A plugin page
                    // steps aside for the drawer, so a stuck one would hide the page.
                    .children(drawer.then(|| {
                        div()
                            .id("sidebar-drawer-backdrop")
                            .test_support()
                            .absolute()
                            .inset_0()
                            .occlude()
                            .on_click(cx.listener(|shell, _, _, cx| {
                                shell.history_overlay_open = false;
                                shell.refresh(cx);
                            }))
                    }))
                    .children(drawer.then(|| {
                        let mut overlay = div().absolute().top_0().h_full().occlude();
                        overlay = if design::is_rtl(cx) {
                            overlay.right_0()
                        } else {
                            overlay.left_0()
                        };
                        overlay.child(render_sidebar(
                            &self.state,
                            &self.skills,
                            connections_summary.as_deref(),
                            &crate::sidebar::HistoryInputs {
                                search: &self.history_search_input,
                                rename: &self.rename_thread_input,
                            },
                            // A drawer scrolls as one list so conversation history
                            // cannot squeeze its navigation out of a small window.
                            SidebarChrome::Short,
                            &self.drawer_keys,
                            cx,
                        ))
                    }));
                let share_groups = self
                    .share_sheet
                    .is_open()
                    .then(|| self.models.read(cx).groups.groups_to_share_with());
                let live_share = share_groups.as_ref().and_then(|_| {
                    self.share_sheet
                        .live(&self.state.projects.book, &self.models.read(cx).groups)
                });
                let share_overlay = share_groups
                    .as_deref()
                    .and_then(|groups| self.share_sheet.render(groups, live_share.as_ref(), cx));
                body = body.children(pane);
                let share_toast = self.share_sheet.toast.clone().map(|message| {
                    let t = design::tokens(cx);
                    h_flex()
                        .id("share-sheet-toast")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(message.clone())
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(t.space.small)
                        .px(t.space.medium)
                        .py(t.space.compact)
                        .sovra_surface(Surface::Subtle, cx)
                        .border_b_1()
                        .border_color(cx.theme().success)
                        .child(
                            div()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(cx.theme().success)
                                .child(format!("✓ {message}")),
                        )
                        .child(
                            design::button("share-sheet-toast-dismiss", "Dismiss", cx)
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(|shell, _, _, cx| {
                                    shell.share_sheet.toast = None;
                                    cx.notify();
                                })),
                        )
                });
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .children(crate::onboarding_bar::render_onboarding_bar(
                        &self.state,
                        self.history_compact,
                        cx,
                    ))
                    .children(share_toast)
                    .child(body)
                    .children(share_overlay)
                    .children(crate::media_lightbox::render(self, cx))
                    .into_any_element()
            }
        }
    }
}

/// `view`, which fills `area` and keeps its looks until it is told that it changed.
///
/// What is kept is only its picture. A program that reads the screen out is told in each
/// frame what is there, and what was not drawn in that frame is not among it, so with one
/// of those connected the view is drawn every time.
pub(crate) fn drawn_when_told<V: Render>(
    view: &Entity<V>,
    area: StyleRefinement,
    read_aloud: bool,
) -> gpui_kit::AnyElement {
    if read_aloud {
        let mut around = div();
        *around.style() = area;
        around.child(view.clone()).into_any_element()
    } else {
        view.clone().cached(area).into_any_element()
    }
}

pub(crate) fn logo(id: &'static str, size: gpui_kit::Rems) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Image)
        .aria_label("Sovra logo")
        .size(size)
        .flex_shrink_0()
        .child(img(design::logo(size)).size_full())
}

/// UI observations and relative history labels share the same wall-clock unit.
pub(crate) fn wall_time() -> sovra_core::Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| {
            i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
        });
    sovra_core::Timestamp(millis)
}

/// A task the form asked the runtime to save, awaiting its `Created` answer.
struct PendingSchedule {
    name: String,
    prompt: String,
    /// The timing the form checked; `None` when the runtime had not yet said
    /// which time zone this is, so the runtime alone checked it.
    cadence: Option<sovra_core::ScheduleCadence>,
}

/// A one-off is placed by the runtime at its own instant (a delay from then,
/// or a date that can turn over at midnight), so only the kind of timing can
/// match; repeating rules must match exactly.
fn same_timing(expected: sovra_core::ScheduleCadence, saved: sovra_core::ScheduleCadence) -> bool {
    use sovra_core::ScheduleCadence::{Once, OnceAt};
    matches!(
        (expected, saved),
        (Once { .. }, Once { .. }) | (OnceAt { .. }, OnceAt { .. })
    ) || expected == saved
}

#[cfg(test)]
mod tests {
    use super::Shell;
    use super::sign_in_url_is_safe;
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Focusable as _, TestAppContext, px, size};
    use sovra_core::NavTab;
    use sovra_runtime::Client;

    fn message_box_focused(
        shell: &gpui_kit::Entity<Shell>,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) -> bool {
        shell.update(cx, |shell, cx| {
            shell
                .composer_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        })
    }

    #[gpui_kit::test]
    fn chat_model_picker_fits_and_escape_preserves_the_draft(cx: &mut TestAppContext) {
        use gpui_kit::component::{Theme, ThemeMode};
        use sovra_core::models::InterfaceScale;

        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut view = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            view = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = view.unwrap();
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let dimensions = size(px(width), px(height));
            cx.simulate_window_resize(window.into(), dimensions);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                cx.update_window(window.into(), |_, window, cx| {
                    crate::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                    Theme::change(mode, Some(window), cx);
                    shell.update(cx, |shell, cx| {
                        shell.fill_composer_draft("my draft", window, cx);
                    });
                    window.render_frame(cx);
                    window.click("chat-model-chip", cx);
                    window.render_frame(cx);
                    let list = window.find("chat-model-scroll").bounds();
                    assert!(
                        list.bottom() <= dimensions.height && list.size.height > px(0.),
                        "{list:?}"
                    );
                    assert!(
                        list.left() >= px(0.) && list.right() <= dimensions.width,
                        "{list:?}"
                    );
                    assert!(window.find("chat-model-cancel").visible());
                    assert!(window.find("chat-models-empty").visible());
                })
                .unwrap();
                cx.simulate_keystrokes(window.into(), "a b escape");
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    assert!(window.try_find("chat-model-picker").is_none());
                    assert!(message_box_focused(&shell, window, cx));
                    assert_eq!(
                        shell.read(cx).composer_input.read(cx).value().as_ref(),
                        "my draft"
                    );
                })
                .unwrap();
            }
        }
    }

    /// New chat leaves the message box focused, from another page and from another field.
    #[gpui_kit::test]
    fn reselecting_chat_keeps_the_model_picker_until_new_chat(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let window = cx.open_window(size(px(1280.), px(1200.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            Root::new(shell, window, cx)
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("chat-model-chip", cx);
            window.render_frame(cx);
            window.click("nav-chat", cx);
            window.render_frame(cx);
            assert!(window.find("chat-model-cancel").visible());
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("chat-model-picker").is_none());
            window.click("chat-model-chip", cx);
            window.render_frame(cx);
            window.click("chat-new-btn", cx);
            window.render_frame(cx);
            assert!(window.try_find("chat-model-picker").is_none());
            assert!(window.find("chat-model-chip").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn new_chat_focuses_the_message_box(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut view = None;
        let window = cx.open_window(size(px(1280.), px(1200.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            view = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = view.unwrap();

        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let empty = shell.read(cx).state.session_id.clone();
            window.click("nav-skills", cx);
            window.render_frame(cx);
            window.click("skill-search", cx);
            window.render_frame(cx);
            assert_ne!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(
                !message_box_focused(&shell, window, cx),
                "the message box starts unfocused"
            );
            window.click("chat-new-btn", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.session_id, empty);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(shell.read(cx).composer_input.read(cx).value().is_empty());
            assert!(
                message_box_focused(&shell, window, cx),
                "New chat focuses the message box"
            );

            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("keep this", window, cx);
            });
            window.click("chat-history-search", cx);
            window.render_frame(cx);
            assert!(
                !message_box_focused(&shell, window, cx),
                "search has the cursor, not the message box"
            );
            window.click("chat-new-btn", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.session_id, empty);
            assert!(shell.read(cx).composer_input.read(cx).value().is_empty());
            assert!(message_box_focused(&shell, window, cx));
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("A real message", window, cx);
            });
            let sent = shell.read(cx).state.session_id.clone();
            window.click("chat-new-btn", cx);
            window.render_frame(cx);
            let fresh = shell.read(cx).state.session_id.clone();
            assert_ne!(fresh, sent);
            assert!(shell.read(cx).composer_input.read(cx).value().is_empty());
            window.click("chat-new-btn", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.session_id, fresh);
            assert!(message_box_focused(&shell, window, cx));
        })
        .unwrap();

        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut view = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            view = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = view.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("chat-new-btn-collapsed").visible());
            // Use a page beside New chat on the compact rail, even at large text sizes.
            window.click("nav-projects", cx);
            window.render_frame(cx);
            assert_ne!(shell.read(cx).state.active_tab, NavTab::Chat);
            window.click("chat-new-btn-collapsed", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(shell.read(cx).composer_input.read(cx).value().is_empty());
            assert!(message_box_focused(&shell, window, cx));
        })
        .unwrap();
    }

    #[test]
    fn only_secure_or_local_sign_in_pages_are_opened() {
        for safe in [
            "https://accounts.example.com/authorize?x=1",
            "HTTPS://example.com",
            "http://127.0.0.1:8765/callback",
            "http://localhost/cb",
            "http://[::1]:9000/cb",
        ] {
            assert!(sign_in_url_is_safe(safe), "{safe}");
        }
        for unsafe_url in [
            "http://example.com/login",
            "http://localhost.evil.example/login",
            "http://127.0.0.1.evil.example/",
            "http://localhost@evil.example/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ftp://127.0.0.1/",
            "https://",
            "",
        ] {
            assert!(!sign_in_url_is_safe(unsafe_url), "{unsafe_url}");
        }
    }
}
