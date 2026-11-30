//! The Code workspace: project sessions, the helper's conversation with every tool
//! call and change, approval cards, and a composer with durable drafts. Domain state
//! belongs to the shell; this view only renders it and sends commands.

mod files;
mod git;
mod transcript;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{EditorState, Input, InputEvent, InputState, Textarea, TextareaState},
    searchable_list::SearchableVec,
    select::{Select, SelectEvent},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, KeyBinding, ListAlignment, ListState, ParentElement as _,
    Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window, div, list,
};
use sovra_core::{
    Command, NavTab,
    code::{
        CodeCommand, CodeEvent, CodeModelChoice, CodeSessionSummary, CodeState, CodeTranscript,
        LANGUAGES, PermissionMode,
    },
    models::ModelKey,
};

use crate::{
    RuntimeClient, Shell,
    design::{self, SovraStyled as _, Surface, TextRole},
    widgets::select::{Choice, Selector, selector},
};

gpui_kit::actions!(
    code_workspace,
    [
        OpenProject,
        ToggleSessions,
        ClosePanel,
        ToggleFiles,
        FindFile
    ]
);

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-o"
            } else {
                "ctrl-shift-o"
            },
            OpenProject,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-j"
            } else {
                "ctrl-shift-j"
            },
            ToggleSessions,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-b"
            } else {
                "ctrl-b"
            },
            ToggleFiles,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-p"
            } else {
                "ctrl-p"
            },
            FindFile,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new("escape", ClosePanel, Some("CodeWorkspace")),
    ]);
}

struct Draft {
    input: Entity<TextareaState>,
    _events: Subscription,
}

#[derive(Clone)]
struct SessionRow {
    id: String,
    title: String,
    folder: String,
    archived: bool,
    /// A turn is running: sessions work in parallel, so the list shows which.
    running: bool,
    /// Tells sessions on the same project's worktrees apart.
    branch: Option<String>,
}

struct Snapshot {
    active: Option<CodeSessionSummary>,
    rows: Vec<SessionRow>,
    files: Vec<String>,
    sandboxed: bool,
    loaded: bool,
    error: Option<String>,
    draft_error: Option<String>,
}

/// What the start page chose for the project it is opening.
#[derive(Clone)]
struct StartChoices {
    model: Option<ModelKey>,
    language: Option<String>,
}

/// What a narrow pane shows while a file is open: the file, the board's pins or the
/// conversation. Wide panes show the file or the pins beside the conversation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Front {
    Chat,
    File,
    Pins,
}

/// How an SVG file tab shows: drawn, or as its source.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawing {
    Picture,
    Source,
}

/// What a tab shows for a file the helper changed: the file, or the change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TabBody {
    File,
    Changes,
}

/// What the main pane shows when a session is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Session,
    /// Open another folder or pick a board.
    Start,
}

#[derive(Default)]
struct OpenPanels {
    sessions: bool,
    instructions: bool,
    rename: bool,
    /// The strip above the conversation, if one is open.
    strip: Strip,
}

/// What the top bar's buttons can open above the conversation.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Strip {
    #[default]
    None,
    /// Permissions, model, instructions, name and git: behind one button.
    More,
    /// Where the project runs: a board or computer over SSH, or this computer.
    Connect,
}

impl Strip {
    /// Opens `strip`, or closes it when it is already open.
    fn toggle(self, strip: Self) -> Self {
        if self == strip { Self::None } else { strip }
    }
}

struct ControlRefresh {
    models: bool,
    selection: bool,
}

pub(crate) struct CodeView {
    shell: WeakEntity<Shell>,
    width_class: design::WidthClass,
    panels: OpenPanels,
    page: Page,
    archived: bool,
    pending: Option<CodeCommand>,
    retry: Option<CodeCommand>,
    notice: Option<String>,
    picker: Option<Task<()>>,
    picking: bool,
    search: Entity<InputState>,
    title: Entity<InputState>,
    mode: Entity<Selector>,
    model: Entity<Selector>,
    /// The board this session deploys to, and its address.
    device: Entity<Selector>,
    address: Entity<InputState>,
    choices: Vec<CodeModelChoice>,
    refresh: ControlRefresh,
    selected: Option<String>,
    drafts: BTreeMap<String, Draft>,
    session_list: ListState,
    shown_sessions: Vec<String>,
    /// Tool calls the developer opened to see their change or output.
    expanded: BTreeSet<String>,
    show_thinking: bool,
    scroll: gpui_kit::ScrollHandle,
    /// Transcript length and last entry size last rendered, to follow new output.
    follow: (usize, usize),
    /// A request carried over from chat, placed in the next open session's composer.
    carried: Option<String>,
    git: Entity<git::GitPanel>,
    /// The Files pane: `None` follows the pane width (shown where a side pane fits),
    /// `Some` is the person's own choice.
    files_open: Option<bool>,
    /// Which of the two the pane shows where the editor and the conversation can't
    /// both fit.
    front: Front,
    /// Folders unfolded in the tree, by [`files::folder_key`].
    expanded_folders: BTreeSet<String>,
    find: Entity<InputState>,
    /// The start page's model choice, applied to the project it opens; `None` is the
    /// chat model.
    start_model: Entity<Selector>,
    start_model_key: Option<ModelKey>,
    /// The session's language and the start page's choice of it.
    language: Entity<Selector>,
    start_language: Entity<Selector>,
    start_language_key: Option<String>,
    /// The start page's choices, captured while it opens a project so they apply to it.
    starting: Option<StartChoices>,
    /// Settings to apply to a project the start page opened, one acknowledged at a time.
    after_open: VecDeque<CodeCommand>,
    /// The editor for the file in front, keyed by session and path.
    editor: Option<((String, String), Entity<EditorState>)>,
    drawing: Drawing,
    tab_body: TabBody,
    /// The pin picked in the Pins view: service id, pin map id, physical pin.
    pin_selection: Option<(String, &'static str, u8)>,
    _subscriptions: Vec<Subscription>,
}

impl CodeView {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a session…"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Session name"));
        let mode = selector(Vec::new(), window, cx);
        let model = selector(Vec::new(), window, cx);
        let device = selector(Vec::new(), window, cx);
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("Board address"));
        let git = cx.new(|cx| git::GitPanel::new(shell.clone(), window, cx));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a file…"));
        let start_model = selector(Vec::new(), window, cx);
        let language = selector(Vec::new(), window, cx);
        let start_language = selector(Vec::new(), window, cx);
        let subscriptions = vec![
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&find, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.find_files(cx);
                }
                cx.notify();
            }),
            cx.subscribe(&start_model, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                view.start_model_key = view
                    .choices
                    .iter()
                    .find(|choice| model_value(&choice.key) == *value)
                    .map(|choice| choice.key.clone());
                cx.notify();
            }),
            cx.subscribe(&start_language, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                view.start_language_key = language_from_value(value);
                cx.notify();
            }),
            cx.subscribe(&language, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                if let Some(session) = view.active(cx) {
                    view.send(
                        CodeCommand::SetLanguage {
                            session_id: session.id,
                            language: language_from_value(value),
                        },
                        cx,
                    );
                }
            }),
            cx.subscribe_in(&title, window, |view, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.rename(cx);
                }
            }),
            cx.subscribe(&mode, |view, _, event, cx| {
                let SelectEvent::Confirm(value) = event;
                if let Some(mode) = PermissionMode::ALL
                    .into_iter()
                    .find(|mode| Some(mode.label()) == value.as_deref())
                    && let Some(session) = view.active(cx)
                {
                    view.send(
                        CodeCommand::SetMode {
                            session_id: session.id,
                            mode,
                        },
                        cx,
                    );
                }
            }),
            cx.subscribe(&model, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                let model = view
                    .choices
                    .iter()
                    .find(|choice| model_value(&choice.key) == *value)
                    .map(|choice| choice.key.clone());
                if value != "default" && model.is_none() {
                    return;
                }
                if let Some(session) = view.active(cx) {
                    view.send(
                        CodeCommand::SetModel {
                            session_id: session.id,
                            model,
                        },
                        cx,
                    );
                }
            }),
        ];
        let device_events = vec![
            cx.subscribe_in(&device, window, |view, _, event, window, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                let Some(session) = view.active(cx) else {
                    return;
                };
                let device = sovra_core::code::device_model(value).map(|model| {
                    // A board's usual address works out of the box; edit it if yours differs.
                    let typed = view.address.read(cx).value().trim().to_owned();
                    let keep = session.device.as_ref().is_some_and(|d| d.model == model.id);
                    let address = if keep && !typed.is_empty() {
                        typed
                    } else if model.kind == sovra_core::code::DeviceKind::Linux {
                        model.address_hint.to_owned()
                    } else {
                        String::new()
                    };
                    view.address
                        .update(cx, |input, cx| input.set_value(address.clone(), window, cx));
                    sovra_core::code::DeviceTarget {
                        model: model.id.to_owned(),
                        address,
                    }
                });
                view.send(
                    CodeCommand::SetDevice {
                        session_id: session.id,
                        device,
                    },
                    cx,
                );
            }),
            cx.subscribe_in(
                &address,
                window,
                |view, input, event: &InputEvent, _, cx| {
                    if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        return;
                    }
                    let Some(session) = view.active(cx) else {
                        return;
                    };
                    let Some(current) = session.device else {
                        return;
                    };
                    let address = input.read(cx).value().trim().to_owned();
                    if address != current.address {
                        view.send(
                            CodeCommand::SetDevice {
                                session_id: session.id,
                                device: Some(sovra_core::code::DeviceTarget {
                                    model: current.model,
                                    address,
                                }),
                            },
                            cx,
                        );
                    }
                },
            ),
        ];
        let mut subscriptions = subscriptions;
        subscriptions.extend(device_events);
        Self {
            shell,
            width_class: design::WidthClass::Compact,
            panels: OpenPanels::default(),
            page: Page::Session,
            archived: false,
            pending: None,
            retry: None,
            notice: None,
            picker: None,
            picking: false,
            search,
            title,
            mode,
            model,
            device,
            address,
            choices: Vec::new(),
            refresh: ControlRefresh {
                models: true,
                selection: true,
            },
            selected: None,
            drafts: BTreeMap::new(),
            // The list only measures rows inside its overdraw and cannot scroll past
            // measured rows: with none, a header that exactly fills a short pane hides
            // every session below it.
            session_list: ListState::new(
                1,
                ListAlignment::Top,
                design::tokens(cx)
                    .layout
                    .list_row_min_height
                    .to_pixels(window.rem_size()),
            ),
            shown_sessions: Vec::new(),
            expanded: BTreeSet::new(),
            show_thinking: false,
            scroll: gpui_kit::ScrollHandle::new(),
            follow: (0, 0),
            carried: None,
            git,
            files_open: None,
            front: Front::Chat,
            expanded_folders: BTreeSet::new(),
            find,
            start_model,
            start_model_key: None,
            language,
            start_language,
            start_language_key: None,
            starting: None,
            after_open: VecDeque::new(),
            editor: None,
            drawing: Drawing::Picture,
            tab_body: TabBody::File,
            pin_selection: None,
            _subscriptions: subscriptions,
        }
    }

    fn active(&self, cx: &App) -> Option<CodeSessionSummary> {
        self.shell
            .upgrade()?
            .read(cx)
            .state
            .code
            .active_session()
            .cloned()
    }

    fn snapshot(&self, cx: &App) -> Snapshot {
        let shell = self
            .shell
            .upgrade()
            .expect("Code view is owned by the live shell");
        let state = &shell.read(cx).state.code;
        let active = state.active_session().cloned();
        Snapshot {
            files: active
                .as_ref()
                .and_then(|s| state.instructions.get(&s.id))
                .map(|files| files.iter().map(|f| f.path.clone()).collect())
                .unwrap_or_default(),
            draft_error: active
                .as_ref()
                .and_then(|s| state.draft_errors.get(&s.id))
                .cloned(),
            active,
            rows: state
                .sessions
                .iter()
                .map(|s| SessionRow {
                    id: s.id.clone(),
                    title: s.title.clone(),
                    folder: s.folder.clone(),
                    archived: s.archived,
                    running: state.transcripts.get(&s.id).is_some_and(|t| t.running),
                    branch: state
                        .git
                        .get(&s.id)
                        .and_then(|git| git.status.as_ref())
                        .and_then(|status| status.branch.clone()),
                })
                .collect(),
            sandboxed: state.sandboxed,
            loaded: state.loaded,
            error: state.error.clone(),
        }
    }

    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            self.send(CodeCommand::Load, cx);
        }
    }

    /// Starts a project for a board in one click (from the board picker elsewhere).
    pub(crate) fn start_board_project(&mut self, model: &str, cx: &mut Context<Self>) {
        self.send(
            CodeCommand::NewBoardProject {
                model: model.to_owned(),
                address: None,
            },
            cx,
        );
    }

    /// Puts a request from chat into the composer of the session that is open, or
    /// the next one opened.
    pub(crate) fn prefill(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.carried = Some(prompt);
        cx.notify();
    }

    pub(crate) fn models_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh.models = true;
        cx.notify();
    }

    /// Sends the next setting queued for a project the start page opened.
    fn next_after_open(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_none()
            && let Some(command) = self.after_open.pop_front()
        {
            self.send(command, cx);
        }
    }

    /// Called after the shell folds the event. This observes form acknowledgements;
    /// it never maintains a second copy of the domain model.
    pub(crate) fn observed(
        &mut self,
        event: &CodeEvent,
        state: &CodeState,
        cx: &mut Context<Self>,
    ) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| acknowledges(pending, event))
        {
            self.pending = None;
            if !matches!(event, CodeEvent::Error(_)) {
                self.retry = None;
            }
            self.next_after_open(cx);
        }
        match event {
            CodeEvent::Loaded { .. } => {
                self.refresh.selection = true;
                if let Some(id) = &state.active {
                    self.send(
                        CodeCommand::Resume {
                            session_id: id.clone(),
                        },
                        cx,
                    );
                }
            }
            CodeEvent::Opened(session) => {
                self.panels.sessions = false;
                self.page = Page::Session;
                self.panels.rename = false;
                self.refresh.selection = true;
                if let Some(choices) = self.starting.take() {
                    if let Some(model) = choices.model {
                        self.after_open.push_back(CodeCommand::SetModel {
                            session_id: session.id.clone(),
                            model: Some(model),
                        });
                    }
                    if let Some(language) = choices.language {
                        self.after_open.push_back(CodeCommand::SetLanguage {
                            session_id: session.id.clone(),
                            language: Some(language),
                        });
                    }
                    self.next_after_open(cx);
                }
                self.refresh_folders(&session.id, state, cx);
            }
            CodeEvent::FileOpened { .. } => {
                // The editor is rebuilt with the fresh text on the next frame.
                self.editor = None;
            }
            CodeEvent::Archived { .. } => {
                if let Some(id) = &state.active {
                    self.send(
                        CodeCommand::Resume {
                            session_id: id.clone(),
                        },
                        cx,
                    );
                }
            }
            CodeEvent::Renamed { .. } => self.panels.rename = false,
            CodeEvent::ModeChanged { .. }
            | CodeEvent::ModelChanged { .. }
            | CodeEvent::LanguageChanged { .. }
            | CodeEvent::DeviceChanged { .. }
            | CodeEvent::Error(_) => self.refresh.selection = true,
            CodeEvent::InstructionsLoaded { .. }
            | CodeEvent::Folder { .. }
            | CodeEvent::FileClosed { .. }
            | CodeEvent::FileSaved { .. }
            | CodeEvent::FilesFound { .. }
            | CodeEvent::FileFailed { .. }
            | CodeEvent::Git { .. }
            | CodeEvent::Committed { .. }
            | CodeEvent::GitFailed { .. }
            | CodeEvent::ApprovalSaved { .. }
            | CodeEvent::ApprovalsCleared { .. }
            | CodeEvent::SlashCommandsLoaded { .. }
            | CodeEvent::Question { .. }
            | CodeEvent::Notice { .. }
            | CodeEvent::DraftSaved { .. }
            | CodeEvent::DraftFailed { .. }
            | CodeEvent::TurnStarted { .. }
            | CodeEvent::Delta { .. }
            | CodeEvent::Call { .. }
            | CodeEvent::Todos { .. }
            | CodeEvent::Undone { .. } => {}
            // The helper may have added or removed files: the tree lists itself again.
            CodeEvent::TurnEnded { session_id, .. } => self.refresh_folders(session_id, state, cx),
        }
        cx.notify();
    }

    fn send(&mut self, command: CodeCommand, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.notice = None;
        self.retry = Some(command.clone());
        match cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Code(command.clone()))
        {
            Ok(()) => self.pending = Some(command),
            Err(error) => self.notice = Some(error.to_string()),
        }
        cx.notify();
    }

    /// Sends a turn command. These don't block the session controls: a turn runs
    /// while the developer keeps working, and its progress arrives as events.
    fn dispatch(&mut self, command: CodeCommand, cx: &mut Context<Self>) {
        if let Err(error) = cx.global::<RuntimeClient>().0.send(Command::Code(command)) {
            self.notice = Some(error.to_string());
        }
        cx.notify();
    }

    /// Sends `prompt` to the helper and clears the composer.
    fn submit(
        &mut self,
        session_id: &str,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if prompt.trim().is_empty() {
            return;
        }
        let running = self.shell.upgrade().is_some_and(|shell| {
            shell
                .read(cx)
                .state
                .code
                .transcripts
                .get(session_id)
                .is_some_and(|transcript| transcript.running)
        });
        if running {
            self.notice =
                Some("The helper is still working. Stop it or wait for it to finish.".into());
            cx.notify();
            return;
        }
        self.dispatch(
            CodeCommand::Send {
                session_id: session_id.to_owned(),
                prompt,
            },
            cx,
        );
        if let Some(draft) = self.drafts.get(session_id) {
            draft
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking || self.pending.is_some() {
            return;
        }
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        self.picking = true;
        self.picker = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |view, _, cx| {
                view.picking = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            if let Some(folder) = path.to_str() {
                                view.send(
                                    CodeCommand::Open {
                                        folder: folder.to_owned(),
                                    },
                                    cx,
                                );
                            } else {
                                view.notice =
                                    Some("The project folder name must be valid UTF-8.".into());
                            }
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        view.notice = Some(
                            "The folder picker could not open. Try Open project again.".into(),
                        );
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.active(cx) {
            self.send(
                CodeCommand::Rename {
                    session_id: session.id,
                    title: self.title.read(cx).value().to_string(),
                },
                cx,
            );
        }
    }

    fn sync_controls(&mut self, snapshot: &Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        if self.refresh.models {
            self.choices = self
                .shell
                .upgrade()
                .map(|s| s.read(cx).code_model_choices(cx))
                .unwrap_or_default();
            self.refresh.models = false;
            self.refresh.selection = true;
        }
        let selected = snapshot.active.as_ref().map(|s| s.id.clone());
        if selected != self.selected {
            self.selected = selected;
            self.refresh.selection = true;
            self.panels.rename = false;
            // A fresh session starts with the conversation, not a strip.
            self.panels.strip = Strip::None;
        }
        if !self.refresh.selection {
            return;
        }
        self.refresh.selection = false;
        let modes: Vec<_> = PermissionMode::ALL
            .into_iter()
            .filter(|mode| mode.available(snapshot.sandboxed))
            .map(|mode| Choice::new(mode.label(), mode.label()))
            .collect();
        self.mode.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(modes), window, cx);
            if let Some(session) = &snapshot.active {
                select.set_selected_value(&session.mode.label().to_owned(), window, cx);
            }
        });
        let mut choices = vec![Choice::new("default", "Use the chat model")];
        choices.extend(self.choices.iter().map(|choice| {
            Choice::new(
                &model_value(&choice.key),
                &format!(
                    "{} · {} · {}",
                    choice.name,
                    choice.connection,
                    if choice.tools {
                        "Tools"
                    } else {
                        "Tool support unconfirmed"
                    }
                ),
            )
        }));
        if let Some(key) = snapshot.active.as_ref().and_then(|s| s.model.as_ref())
            && !self.choices.iter().any(|choice| &choice.key == key)
        {
            choices.push(Choice::new(
                &model_value(key),
                &format!("{} · unavailable", key.model_id),
            ));
        }
        let languages: Vec<Choice> = std::iter::once(Choice::new("any", "Let the helper decide"))
            .chain(LANGUAGES.iter().map(|name| Choice::new(name, name)))
            .collect();
        let session_language = snapshot
            .active
            .as_ref()
            .and_then(|s| s.language.clone())
            .unwrap_or_else(|| "any".to_owned());
        self.language.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(languages.clone()), window, cx);
            select.set_selected_value(&session_language, window, cx);
        });
        let start_language = self
            .start_language_key
            .clone()
            .unwrap_or_else(|| "any".to_owned());
        self.start_language.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(languages), window, cx);
            select.set_selected_value(&start_language, window, cx);
        });
        let start_choices = choices.clone();
        let start_value = self
            .start_model_key
            .as_ref()
            .map_or_else(|| "default".to_owned(), model_value);
        self.start_model.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(start_choices), window, cx);
            select.set_selected_value(&start_value, window, cx);
        });
        self.model.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(choices), window, cx);
            let value = snapshot
                .active
                .as_ref()
                .and_then(|s| s.model.as_ref())
                .map_or_else(|| "default".into(), model_value);
            select.set_selected_value(&value, window, cx);
        });
        let mut boards = vec![Choice::new("none", "No board: just this computer")];
        boards.extend(
            sovra_core::code::DEVICE_MODELS
                .iter()
                .map(|model| Choice::new(model.id, model.name)),
        );
        let current = snapshot.active.as_ref().and_then(|s| s.device.clone());
        self.device.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(boards), window, cx);
            let value = current
                .as_ref()
                .map_or("none", |d| d.model.as_str())
                .to_owned();
            select.set_selected_value(&value, window, cx);
        });
        let address = current.map(|d| d.address).unwrap_or_default();
        self.address
            .update(cx, |input, cx| input.set_value(address, window, cx));
    }

    fn draft(
        &mut self,
        session: &CodeSessionSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(draft) = self.drafts.get(&session.id) {
            return draft.input.clone();
        }
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder("Ask for a change, a fix or an explanation…")
                .submit_on_enter(true)
                .auto_grow(2, 8);
            state.set_value(session.draft.clone(), window, cx);
            state
        });
        let session_id = session.id.clone();
        let mut sent = session.draft.clone();
        let send_id = session.id.clone();
        let events =
            cx.subscribe_in(
                &input,
                window,
                move |view, input, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { shift: false, .. } = event {
                        let prompt = input.read(cx).value().to_string();
                        view.submit(&send_id, prompt, window, cx);
                        return;
                    }
                    if matches!(event, InputEvent::Change) {
                        let draft = input.read(cx).value().to_string();
                        // One edit can raise several change events; save each text once.
                        if draft == sent {
                            return;
                        }
                        sent.clone_from(&draft);
                        if let Err(error) = cx.global::<RuntimeClient>().0.send(Command::Code(
                            CodeCommand::SaveDraft {
                                session_id: session_id.clone(),
                                draft,
                            },
                        )) {
                            view.notice = Some(error.to_string());
                        }
                        cx.notify();
                    }
                },
            );
        self.drafts.insert(
            session.id.clone(),
            Draft {
                input: input.clone(),
                _events: events,
            },
        );
        input
    }

    fn sessions(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search.read(cx).value().to_lowercase();
        let rows: Vec<_> = snapshot
            .rows
            .iter()
            .filter(|row| {
                row.archived == self.archived
                    && format!("{} {}", row.title, row.folder)
                        .to_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect();
        let ids: Vec<_> = rows.iter().map(|row| row.id.clone()).collect();
        if ids != self.shown_sessions {
            self.session_list.reset(rows.len() + 1);
            self.shown_sessions = ids;
        }
        let active = snapshot.active.as_ref().map(|session| session.id.clone());
        div()
            .id("code-session-list")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .sovra_surface(Surface::Chrome, cx)
            .overflow_hidden()
            .child(
                list(
                    self.session_list.clone(),
                    cx.processor(move |view, index, _, cx| {
                        if index == 0 {
                            view.session_header(rows.is_empty(), cx)
                        } else if let Some(row) = rows.get(index - 1) {
                            view.session_row(row, active.as_deref() == Some(&row.id), cx)
                        } else {
                            div().into_any_element()
                        }
                    }),
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn session_header(&self, empty: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut header = v_flex()
            .w_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Chrome, cx)
            .child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Projects"),
                    )
                    .child(
                        design::button("code-new", "New", cx)
                            .ghost()
                            .icon(IconName::Plus)
                            .accessibility_label("Start something new")
                            .tooltip("Open another folder or connect a board")
                            .selected(self.page == Page::Start)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.page = match view.page {
                                    Page::Session => Page::Start,
                                    Page::Start => Page::Session,
                                };
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("code-close-sessions", "Close", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.panels.sessions = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                Input::new(&self.search)
                    .id("code-session-search")
                    .aria_label("Find a Code session")
                    .w_full(),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::button("code-recent", "Recent", cx)
                            .ghost()
                            .selected(!self.archived)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.archived = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("code-archived", "Archived", cx)
                            .ghost()
                            .selected(self.archived)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.archived = true;
                                cx.notify();
                            })),
                    ),
            );

        if empty {
            header = header.child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child(if self.search.read(cx).value().is_empty() {
                        "No sessions here yet."
                    } else {
                        "No matching sessions."
                    }),
            );
        }
        header.into_any_element()
    }

    fn session_row(&self, row: &SessionRow, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = row.id.clone();
        div()
            .w_full()
            .min_w_0()
            .px(t.space.medium)
            .pb(t.space.compact)
            .child(
                design::button(format!("code-session-{id}"), "", cx)
                    .ghost()
                    .selected(active)
                    .w_full()
                    .h_auto()
                    .min_h(t.layout.control_height)
                    .py(t.space.compact)
                    .accessibility_label(format!(
                        "{} {}{}",
                        if row.archived { "Restore" } else { "Resume" },
                        row.title,
                        if row.running { ", working" } else { "" }
                    ))
                    .disabled(self.pending.is_some())
                    .child(
                        v_flex()
                            .min_w_0()
                            .w_full()
                            .items_start()
                            .gap(t.space.hair)
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(t.space.compact)
                                    .children(row.running.then(|| {
                                        Icon::new(IconName::LoaderCircle)
                                            .text_color(t.text_secondary)
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .sovra_text(TextRole::Body, cx)
                                            .child(row.title.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(t.text_secondary)
                                    .child(match &row.branch {
                                        Some(branch) => format!("{branch} · {}", row.folder),
                                        None => row.folder.clone(),
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.send(
                            CodeCommand::Resume {
                                session_id: id.clone(),
                            },
                            cx,
                        );
                    })),
            )
            .into_any_element()
    }

    fn project(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let Some(session) = snapshot
            .active
            .clone()
            .filter(|_| self.page == Page::Session)
        else {
            return self.welcome(snapshot, cx);
        };
        let transcript = self.shell.upgrade().and_then(|shell| {
            shell
                .read(cx)
                .state
                .code
                .transcripts
                .get(&session.id)
                .cloned()
        });
        let entries = transcript.as_ref().map_or(0, |t| t.entries.len());
        let tail = transcript
            .as_ref()
            .and_then(|t| t.entries.last())
            .map(entry_size)
            .unwrap_or_default();
        if (entries, tail) != self.follow {
            // New output keeps the newest line in view, as a terminal does.
            self.follow = (entries, tail);
            self.scroll.scroll_to_bottom();
        }
        let mut column = v_flex()
            .w_full()
            .max_w(t.chat.column_width)
            .min_w_0()
            .gap(t.space.large)
            .p(t.space.large);
        match self.panels.strip {
            Strip::Connect => column = column.child(self.connect_panel(cx)),
            Strip::More => column = column.child(self.more_strip(&session, snapshot, cx)),
            Strip::None => {}
        }
        column = column.child(self.transcript(&session.id, session.mode, transcript.as_ref(), cx));
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .id("code-workspace-scroll")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .min_h(t.layout.control_height)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(h_flex().w_full().min_w_0().justify_center().child(column)),
            )
            .child(self.composer(&session, snapshot, transcript.as_ref(), window, cx))
            .into_any_element()
    }

    /// Where the project runs. With a session it changes that session's target; on
    /// the start screen it creates a project for the board.
    /// Where a board project runs: the board and its address.
    fn connect_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("code-connect-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Where this project runs"),
            )
            .child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("The board, then its address as you would type it after `ssh` (for example pi@raspberrypi.local). Sovra uses your SSH keys; it never asks the board for a password. USB boards need no address."),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(t.diff.picker_width)
                            .min_w_0()
                            .h(t.layout.control_height)
                            .child(
                                Select::new(&self.device)
                                    .cursor_pointer()
                                    .id("code-device")
                                    .accessibility_label("Board or computer")
                                    .disabled(self.pending.is_some())
                                    .size_full(),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(t.diff.picker_width)
                            .min_w_0()
                            .child(
                                Input::new(&self.address)
                                    .id("code-device-address")
                                    .aria_label("Address, such as pi@raspberrypi.local")
                                    .w_full(),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Everything a beginner never needs to see: permissions, model, instructions,
    /// the session's name and git. One button opens it.
    fn more_strip(
        &mut self,
        session: &CodeSessionSummary,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = session.id.clone();
        let path = session.folder.clone();
        let mut header = v_flex()
            .id("code-more-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .id("code-session-title")
                            .test_support()
                            // A zero basis lets the buttons squeeze a long title to a
                            // sliver; a real basis wraps them onto their own line instead.
                            .flex_1()
                            .flex_basis(t.layout.card_min_width)
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(session.title.clone()),
                    )
                    .child(
                        design::button("code-rename", "Rename", cx)
                            .ghost()
                            .disabled(self.pending.is_some())
                            .on_click(cx.listener(|view, _, window, cx| {
                                if let Some(session) = view.active(cx) {
                                    view.title.update(cx, |input, cx| {
                                        input.set_value(session.title, window, cx);
                                    });
                                    view.panels.rename = true;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        design::button("code-archive", "Archive", cx)
                            .ghost()
                            .disabled(self.pending.is_some())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.send(
                                    CodeCommand::Archive {
                                        session_id: id.clone(),
                                    },
                                    cx,
                                );
                            })),
                    ),
            );
        header = header.child(
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(path),
        );
        self.git.update(cx, |panel, _| panel.show(&session.id));
        header = header.child(self.git.clone());
        if self.panels.rename {
            header = header.child(
                v_flex()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        Input::new(&self.title)
                            .id("code-session-name")
                            .aria_label("Session name")
                            .w_full(),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::primary_button("code-save-name", "Save name", cx)
                                    .disabled(self.pending.is_some())
                                    .on_click(cx.listener(|view, _, _, cx| view.rename(cx))),
                            )
                            .child(
                                design::button("code-cancel-name", "Cancel", cx)
                                    .ghost()
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.panels.rename = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }
        // Mode and model sit side by side and wrap under each other when narrow.
        header = header.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    div()
                        .flex_1()
                        .flex_basis(t.diff.picker_width)
                        .min_w_0()
                        .h(t.layout.control_height)
                        .child(
                            Select::new(&self.mode)
                                .cursor_pointer()
                                .id("code-mode")
                                .accessibility_label("Code permission mode")
                                .disabled(self.pending.is_some())
                                .size_full(),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .flex_basis(t.diff.picker_width)
                        .min_w_0()
                        .h(t.layout.control_height)
                        .child(
                            Select::new(&self.model)
                                .cursor_pointer()
                                .id("code-model")
                                .accessibility_label("Code session model")
                                .disabled(self.pending.is_some())
                                .size_full(),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .flex_basis(t.diff.picker_width)
                        .min_w_0()
                        .h(t.layout.control_height)
                        .child(
                            Select::new(&self.language)
                                .cursor_pointer()
                                .id("code-language")
                                .accessibility_label("Language for new code")
                                .disabled(self.pending.is_some())
                                .size_full(),
                        ),
                ),
        );
        if let Some(draft) = self.drafts.get(&session.id) {
            let copy = draft.input.clone();
            header = header.child(
                design::button("code-copy-draft", "Copy draft", cx)
                    .ghost()
                    .icon(IconName::Copy)
                    .tooltip("Copy what is in the message box")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            copy.read(cx).value().to_string(),
                        ));
                    }),
            );
        }
        let mut notes = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .flex_1()
                    .flex_basis(t.layout.card_min_width)
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(mode_description(session.mode)),
            );
        if self.choices.is_empty() {
            notes = notes.child(
                design::button("code-manage-models", "Set up a model", cx)
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| {
                        let _ = view
                            .shell
                            .update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                    })),
            );
        }
        notes = notes
            .child(
                design::button(
                    "code-instructions",
                    format!("Instructions · {}", snapshot.files.len()),
                    cx,
                )
                .ghost()
                .selected(self.panels.instructions)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.panels.instructions = !view.panels.instructions;
                    cx.notify();
                })),
            )
            .child(
                design::button("code-thinking", "Show thinking", cx)
                    .ghost()
                    .selected(self.show_thinking)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.show_thinking = !view.show_thinking;
                        cx.notify();
                    })),
            );
        header = header.child(notes);
        if self.panels.instructions {
            header = header.child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child("Instructions apply from the project root to this folder. Permission controls still apply."),
            );
            for file in &snapshot.files {
                header = header.child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(file.clone()),
                );
            }
            if snapshot.files.is_empty() {
                header = header.child(
                    div()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .child("No AGENTS.md or CLAUDE.md files were found for this folder."),
                );
            }
        }
        header.into_any_element()
    }

    fn composer(
        &mut self,
        session: &CodeSessionSummary,
        snapshot: &Snapshot,
        transcript: Option<&CodeTranscript>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let draft = self.draft(session, window, cx);
        if let Some(prompt) = self.carried.take() {
            draft.update(cx, |input, cx| input.set_value(prompt, window, cx));
        }
        let text = draft.read(cx).value().to_string();
        let saved = text == session.draft;
        let running = transcript.is_some_and(|t| t.running);
        let undoable = transcript.is_some_and(|t| t.undoable) && !running;
        let mut actions = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .id("code-draft-status")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .role(Role::Status)
                    .aria_label(if snapshot.draft_error.is_some() {
                        "Draft could not be saved"
                    } else if saved {
                        "Draft saved"
                    } else {
                        "Saving draft"
                    })
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(snapshot.draft_error.clone().unwrap_or_else(|| {
                        if running {
                            "The helper is working. You can keep typing.".into()
                        } else {
                            "Enter sends · Shift+Enter for a new line".into()
                        }
                    })),
            );
        if undoable {
            let id = session.id.clone();
            actions = actions.child(
                design::button("code-undo", "Undo changes", cx)
                    .tooltip("Put every file the last request changed back the way it was.")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::Undo {
                                session_id: id.clone(),
                            },
                            cx,
                        );
                    })),
            );
        }
        let id = session.id.clone();
        actions = if running {
            actions.child(
                design::button("code-stop", "Stop", cx)
                    .icon(IconName::Square)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::Stop {
                                session_id: id.clone(),
                            },
                            cx,
                        );
                    })),
            )
        } else {
            actions.child(
                design::primary_button("code-send", "Send", cx)
                    .icon(IconName::Send)
                    .disabled(text.trim().is_empty())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let prompt = view
                            .drafts
                            .get(&id)
                            .map(|draft| draft.input.read(cx).value().to_string())
                            .unwrap_or_default();
                        view.submit(&id, prompt, window, cx);
                    })),
            )
        };
        div()
            .id("code-composer")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            // In a short window the conversation keeps at least half the height.
            .max_h(gpui_kit::relative(0.5))
            .overflow_y_scroll()
            .border_t_1()
            .border_color(cx.theme().border)
            .sovra_surface(Surface::Chrome, cx)
            .child(
                h_flex().w_full().min_w_0().justify_center().child(
                    v_flex()
                        .w_full()
                        .max_w(t.chat.column_width)
                        .min_w_0()
                        .gap(t.space.small)
                        .p(t.space.medium)
                        .child(
                            div().id("code-draft").test_support().w_full().child(
                                Textarea::new(&draft)
                                    .aria_label("Describe your next code change")
                                    .w_full(),
                            ),
                        )
                        .child(actions),
                ),
            )
            .into_any_element()
    }

    fn welcome(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let busy = self.pending.is_some() || self.picking;
        // One row per step: a number, what it is, the one control for it. Rows wrap in
        // a narrow pane so the control drops under its label.
        let step = |number: &'static str,
                    title: &'static str,
                    hint: &'static str,
                    control: AnyElement,
                    cx: &mut Context<Self>| {
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.medium)
                .py(t.space.small)
                .child(
                    div()
                        .flex_shrink_0()
                        .w(t.layout.control_height)
                        .h(t.layout.control_height)
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .sovra_surface(Surface::Chrome, cx)
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(number),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .flex_basis(t.layout.filter_width)
                        .min_w_0()
                        .gap(t.space.hair)
                        .child(div().sovra_text(TextRole::SectionTitle, cx).child(title))
                        .child(
                            div()
                                .whitespace_normal()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(hint),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .flex_basis(t.diff.picker_width)
                        .min_w_0()
                        .child(control),
                )
        };
        let model_control = if self.choices.is_empty() {
            design::button("code-start-models", "Add an AI model", cx)
                .outline()
                .w_full()
                .tooltip("Connect a model provider first; the chat uses the same one")
                .on_click(cx.listener(|view, _, _, cx| {
                    let _ = view
                        .shell
                        .update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                }))
                .into_any_element()
        } else {
            div()
                .w_full()
                .h(t.layout.control_height)
                .child(
                    Select::new(&self.start_model)
                        .cursor_pointer()
                        .id("code-start-model")
                        .accessibility_label("Model for the helper")
                        .disabled(busy)
                        .size_full(),
                )
                .into_any_element()
        };
        let folder_control = design::primary_button("code-start-project", "Choose a folder…", cx)
            .icon(IconName::FolderOpen)
            .w_full()
            .disabled(busy)
            .on_click(cx.listener(Self::open_clicked))
            .into_any_element();
        let language_control = div()
            .w_full()
            .h(t.layout.control_height)
            .child(
                Select::new(&self.start_language)
                    .cursor_pointer()
                    .id("code-start-language")
                    .accessibility_label("Language for new code")
                    .disabled(busy)
                    .size_full(),
            )
            .into_any_element();
        let card = v_flex()
            .id("code-start-card")
            .test_support()
            .w_full()
            .min_w_0()
            .px(t.space.large)
            .py(t.space.small)
            .rounded(t.radius.card)
            .sovra_surface(Surface::Subtle, cx)
            .child(step(
                "1",
                "Model",
                "The AI that writes the code. The chat model is a fine default.",
                model_control,
                cx,
            ))
            .child(div().w_full().h(t.layout.hairline).bg(cx.theme().border))
            .child(step(
                "2",
                "Folder",
                "Where the project lives. An empty folder is fine; the helper starts it for you.",
                folder_control,
                cx,
            ))
            .child(div().w_full().h(t.layout.hairline).bg(cx.theme().border))
            .child(step(
                "3",
                "Language",
                "Any language works. A preference for new code; existing projects keep theirs.",
                language_control,
                cx,
            ));
        let mut body = v_flex()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .gap(t.space.large)
            .p(t.space.large)
            .py(t.space.section)
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap(t.space.small)
                    .child(Icon::new(IconName::Code).size(t.layout.logo_medium))
                    .child(
                        div()
                            .sovra_text(TextRole::Display, cx)
                            .child("What do you want to build?"),
                    )
                    .child(
                        div()
                            .whitespace_normal()
                            .text_center()
                            .sovra_text(TextRole::Body, cx)
                            .text_color(t.text_secondary)
                            .child("Pick a model, choose a folder and say what you want. The helper reads and writes the code, draws what you ask for and shows every change."),
                    ),
            )
            .children(self.carried.as_ref().map(|prompt| {
                div()
                    .id("code-carried")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_center()
                    .sovra_text(TextRole::Caption, cx)
                    .child(format!(
                        "Open a project to continue: “{}”",
                        prompt.chars().take(200).collect::<String>()
                    ))
            }))
            .child(card);
        let recent: Vec<_> = snapshot
            .rows
            .iter()
            .filter(|row| !row.archived)
            .take(5)
            .cloned()
            .collect();
        if !recent.is_empty() {
            let mut list = v_flex().w_full().min_w_0().gap(t.space.compact).child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Recent projects"),
            );
            for row in &recent {
                list = list.child(self.session_row(row, false, cx));
            }
            body = body.child(list);
        }
        div()
            .id("code-workspace-scroll")
            .test_support()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_y_scroll()
            .child(h_flex().w_full().min_w_0().justify_center().child(body))
            .into_any_element()
    }

    /// One row: Projects, Files, the project, More. A board project adds where it runs
    /// and Deploy.
    fn top_bar(
        &mut self,
        snapshot: &Snapshot,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let session = snapshot
            .active
            .clone()
            .filter(|_| self.page == Page::Session);
        let running = session.as_ref().is_some_and(|session| {
            self.shell.upgrade().is_some_and(|shell| {
                shell
                    .read(cx)
                    .state
                    .code
                    .transcripts
                    .get(&session.id)
                    .is_some_and(|transcript| transcript.running)
            })
        });
        let chip_width = t.layout.detail_width;
        let mut bar = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.small)
            .p(t.space.small)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                design::button(
                    "code-toggle-sessions",
                    if compact { "" } else { "Projects" },
                    cx,
                )
                .ghost()
                .icon(IconName::PanelLeftOpen)
                .accessibility_label("Projects")
                .tooltip("Your projects")
                .selected(self.panels.sessions)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.panels.sessions = !view.panels.sessions;
                    cx.notify();
                })),
            );
        let Some(session) = session else {
            return bar.into_any_element();
        };
        let shown = self.files_open.unwrap_or(self.width_class.fits_side_pane());
        bar = bar.child(
            design::button("code-toggle-files", if compact { "" } else { "Files" }, cx)
                .ghost()
                .icon(IconName::Folder)
                .accessibility_label("Files")
                .tooltip("The project's files (⌘B). Click one to read it.")
                .selected(shown)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.files_open = Some(!shown);
                    cx.notify();
                })),
        );
        let path = session.folder.clone();
        bar = bar.child(
            design::button("code-project-path", "", cx)
                .ghost()
                .icon(IconName::FolderOpen)
                .accessibility_label("Copy project folder path")
                .tooltip(path.clone())
                .children((!compact).then(|| {
                    div()
                        .min_w_0()
                        .max_w(chip_width)
                        .truncate()
                        .sovra_text(TextRole::Body, cx)
                        .child(session.title.clone())
                }))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                }),
        );
        if let Some(device) = session.device.as_ref() {
            let target = if device.address.trim().is_empty() {
                device.name().to_owned()
            } else {
                format!("{} · {}", device.name(), device.address.trim())
            };
            bar = bar.child(
                design::button("code-target", "", cx)
                    .ghost()
                    .icon(IconName::Cpu)
                    .accessibility_label(format!("Runs on {target}. Change where it runs"))
                    .tooltip(format!("Runs on {target}. Click to change where it runs."))
                    .selected(self.panels.strip == Strip::Connect)
                    .children((!compact).then(|| {
                        div()
                            .min_w_0()
                            .max_w(chip_width)
                            .truncate()
                            .sovra_text(TextRole::Caption, cx)
                            .child(target.clone())
                    }))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.panels.strip = view.panels.strip.toggle(Strip::Connect);
                        cx.notify();
                    })),
            );
        }
        bar = bar.child(div().flex_1().min_w_0()).child(
            design::button("code-more", if compact { "" } else { "More" }, cx)
                .ghost()
                .icon(IconName::Settings)
                .accessibility_label(
                    "More: permissions, model, language, instructions, name and git",
                )
                .tooltip("Permissions, model, language, instructions, name and git")
                .selected(self.panels.strip == Strip::More)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.panels.strip = view.panels.strip.toggle(Strip::More);
                    cx.notify();
                })),
        );
        if let Some(device) = session.device.as_ref() {
            let id = session.id.clone();
            bar = bar.child(
                design::primary_button("code-deploy", if compact { "" } else { "Deploy" }, cx)
                    .icon(IconName::Rocket)
                    .accessibility_label(format!("Deploy to {}", device.name()))
                    .tooltip("Copy this project to the board, start it and show what it does. Each command asks first in Manual mode.")
                    .disabled(running || self.pending.is_some())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::Deploy {
                                session_id: id.clone(),
                            },
                            cx,
                        );
                    })),
            );
        }
        bar.into_any_element()
    }

    fn open_clicked(
        &mut self,
        _: &gpui_kit::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.starting = Some(StartChoices {
            model: self.start_model_key.clone(),
            language: self.start_language_key.clone(),
        });
        self.choose_folder(window, cx);
    }
}

impl Render for CodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let snapshot = self.snapshot(cx);
        self.sync_controls(&snapshot, window, cx);
        let docked = self.width_class.fits_detail_pane();
        // A one-line toolbar leaves short windows room for the sessions list.
        let compact = self.width_class == design::WidthClass::Compact;
        let mut root = v_flex()
            .id("code-workspace")
            .test_support()
            .key_context("CodeWorkspace")
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .sovra_surface(Surface::Canvas, cx)
            .on_action(
                cx.listener(|view, _: &OpenProject, window, cx| view.choose_folder(window, cx)),
            )
            .on_action(cx.listener(|view, _: &ToggleSessions, _, cx| {
                view.panels.sessions = !view.panels.sessions;
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &ClosePanel, _, cx| {
                view.panels.sessions = false;
                view.panels.rename = false;
                view.panels.strip = Strip::None;
                if !view.width_class.fits_side_pane() {
                    // Overlays close; the conversation comes back.
                    view.files_open = Some(false);
                    view.front = Front::Chat;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &ToggleFiles, _, cx| {
                let shown = view.files_open.unwrap_or(view.width_class.fits_side_pane());
                view.files_open = Some(!shown);
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &FindFile, window, cx| {
                view.files_open = Some(true);
                view.find.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
            }))
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.width_class
            }))
            .child(self.top_bar(&snapshot, compact, cx));
        if self.pending.is_some() || self.picking {
            root = root.child(
                div()
                    .id("code-operation-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Working on your session")
                    .px(t.space.medium)
                    .sovra_text(TextRole::Caption, cx)
                    .child(if self.picking {
                        "Choose a project folder…"
                    } else if !snapshot.loaded {
                        "Opening your sessions…"
                    } else {
                        "Saving your session…"
                    }),
            );
        } else if let Some(error) = self.notice.as_ref().or(snapshot.error.as_ref()) {
            root = root.child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .p(t.space.small)
                    .child(
                        div()
                            .id("code-error")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(error.clone())
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child(error.clone()),
                    )
                    .child(
                        design::button("code-retry", "Retry", cx).on_click(cx.listener(
                            |view, _, _, cx| {
                                if let Some(command) = view.retry.clone() {
                                    view.send(command, cx);
                                } else {
                                    view.load(cx);
                                }
                            },
                        )),
                    ),
            );
        }
        let side = self.width_class.fits_side_pane();
        let session = snapshot
            .active
            .clone()
            .filter(|_| self.page == Page::Session);
        let files_open = session.is_some() && self.files_open.unwrap_or(side);
        let mut panes = h_flex().flex_1().min_w_0().min_h_0();
        let rail = |pane: AnyElement, cx: &mut Context<Self>| {
            div()
                .w(t.layout.sidebar_width)
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .border_r_1()
                .border_color(cx.theme().border)
                .child(pane)
        };
        let main = |pane: AnyElement| div().flex_1().min_w_0().min_h_0().h_full().child(pane);
        if side {
            if self.panels.sessions && docked {
                let sessions = self.sessions(&snapshot, cx);
                panes = panes.child(rail(sessions, cx));
            }
            if let Some(session) = session.as_ref().filter(|_| files_open) {
                let files = self.files_pane(session, false, cx);
                panes = panes.child(rail(files, cx));
            }
            let editor = session.as_ref().and_then(|session| match self.front {
                Front::Pins => self.pins_pane(session, docked, cx),
                Front::File => self.editor_pane(session, docked, window, cx),
                Front::Chat if docked => self.editor_pane(session, docked, window, cx),
                Front::Chat => None,
            });
            match editor {
                // Cursor's shape: the file in the middle, the conversation at the right.
                Some(editor) if docked => {
                    let chat = self.project(&snapshot, window, cx);
                    panes = panes.child(main(editor)).child(
                        div()
                            .w(t.layout.companion_width)
                            .h_full()
                            .min_h_0()
                            .flex_shrink_0()
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .child(chat),
                    );
                }
                Some(editor) => panes = panes.child(main(editor)),
                None => {
                    let chat = self.project(&snapshot, window, cx);
                    panes = panes.child(main(chat));
                }
            }
            if self.panels.sessions && !docked {
                // Not enough room beside the files: the list takes the whole pane.
                let sessions = self.sessions(&snapshot, cx);
                panes = h_flex().flex_1().min_w_0().min_h_0().child(main(sessions));
            }
        } else {
            let pane = if self.panels.sessions {
                self.sessions(&snapshot, cx)
            } else if let Some(session) = session.as_ref().filter(|_| files_open) {
                self.files_pane(session, true, cx)
            } else if let Some(editor) = session.as_ref().and_then(|session| match self.front {
                Front::Pins => self.pins_pane(session, false, cx),
                Front::File => self.editor_pane(session, false, window, cx),
                Front::Chat => None,
            }) {
                editor
            } else {
                self.project(&snapshot, window, cx)
            };
            panes = panes.child(main(pane));
        }
        root.child(panes)
    }
}

/// How much an entry has grown, cheaply: streamed text and output only append.
fn entry_size(entry: &sovra_core::code::CodeEntry) -> usize {
    match entry {
        sovra_core::code::CodeEntry::Prompt(text)
        | sovra_core::code::CodeEntry::Notice { text, .. } => text.len(),
        sovra_core::code::CodeEntry::Reply { text, thinking } => text.len() + thinking.len(),
        sovra_core::code::CodeEntry::Call(call) => call.output.len() + call.state as usize,
    }
}

fn model_value(key: &ModelKey) -> String {
    format!(
        "{}:{}{}",
        key.connection_id.len(),
        key.connection_id,
        key.model_id
    )
}

/// A picker value back into a language; `any` is no preference.
fn language_from_value(value: &str) -> Option<String> {
    (value != "any").then(|| value.to_owned())
}

fn mode_description(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Manual => "Review edits and changing commands before they run.",
        PermissionMode::AcceptEdits => {
            "Allow project edits. Changing commands still ask for approval."
        }
        PermissionMode::Plan => "Explore the project and prepare a plan before editing files.",
        PermissionMode::Auto => {
            "Allow project edits; commands need approval unless safely sandboxed."
        }
        PermissionMode::Bypass => {
            "Use the active sandbox without routine approval prompts. Explicit ask and deny rules still apply."
        }
    }
}

fn acknowledges(command: &CodeCommand, event: &CodeEvent) -> bool {
    if matches!(event, CodeEvent::Error(_)) {
        return true;
    }
    match (command, event) {
        (CodeCommand::Load, CodeEvent::Loaded { .. })
        | (CodeCommand::Open { .. } | CodeCommand::NewBoardProject { .. }, CodeEvent::Opened(_)) => {
            true
        }
        (CodeCommand::Resume { session_id }, CodeEvent::Opened(session)) => {
            *session_id == session.id
        }
        (CodeCommand::Rename { session_id: a, .. }, CodeEvent::Renamed { session_id: b, .. })
        | (CodeCommand::Archive { session_id: a }, CodeEvent::Archived { session_id: b })
        | (
            CodeCommand::SetMode { session_id: a, .. },
            CodeEvent::ModeChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetModel { session_id: a, .. },
            CodeEvent::ModelChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetLanguage { session_id: a, .. },
            CodeEvent::LanguageChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetDevice { session_id: a, .. },
            CodeEvent::DeviceChanged { session_id: b, .. },
        ) => a == b,
        _ => false,
    }
}
