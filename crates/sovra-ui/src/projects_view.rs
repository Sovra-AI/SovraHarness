//! Projects: one named place for the chats, files and notes of one piece of work.
//!
//! Saved state is folded by the shell (`WorkspaceState::projects`); this view
//! keeps only what is being typed. A name is enough to start, one **Add**
//! button takes everything, and a section appears once there is something in it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, WindowExt as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, ExternalPaths, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::artifacts::ArtifactKind;
use sovra_core::file_index::IndexStatus;
use sovra_core::projects::SavedRecording;
use sovra_core::projects::{
    MAX_PROJECT_ABOUT, MAX_PROJECT_NAME, MAX_PROJECT_NOTE, OfferedProject, Project, ProjectCommand,
    ProjectSource, RecordingSource, SourceKind, offered_projects,
};
use sovra_core::{Command, Timestamp, format_relative_time};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::{PendingDelete, Shell, wall_time};
use crate::widgets::record_fields::{input, textarea};

mod actions;
mod board;
pub(crate) mod chat;
mod code;
mod library;
mod meetings;
mod reader;
mod recording;
pub(crate) use recording::recording_banner;
mod sharing;

/// Chats offered under **Add**: the recent ones; older ones are one search away.
const OFFERED_CHATS: usize = 20;

/// A row that goes away when pressed lets the next one slide under the pointer.
/// The second press of a double-click must not land on that one.
const ROW_PAUSE: std::time::Duration = std::time::Duration::from_millis(500);

/// What is open under the project's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Closed,
    Agents,
    Reader,
    Saved,
    Add,
    Note,
    Coding,
    Chats,
    Conversations,
    Sources,
    Name,
    About,
    Board,
    Meetings,
    Record,
    Share,
}

/// Whether the next frame moves keyboard focus to the page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PageFocus {
    Kept,
    /// The page was just arrived at or changed.
    Wanted,
}

pub(crate) struct ProjectsView {
    shell: WeakEntity<Shell>,
    name: Entity<InputState>,
    rename: Entity<InputState>,
    find_chat: Entity<InputState>,
    library: library::Library,
    about: Entity<TextareaState>,
    note: Entity<TextareaState>,
    /// Rename, Instructions and Delete are showing.
    more: bool,
    panel: Panel,
    board: board::BoardState,
    reader: reader::Reader,
    meetings: meetings::MeetingsState,
    recording_source: RecordingSource,
    /// The project being created; the typed name stays until it exists.
    creating: Option<String>,
    /// The page itself. When the page changes, the control that was pressed
    /// is gone; focus moves here so Tab and Escape still have a place to start.
    pub(crate) page_focus: gpui_kit::FocusHandle,
    focus: PageFocus,
    /// The panel on the last frame, to notice one closing.
    panel_shown: Panel,
    /// A chat the person is putting into a project.
    filing: Option<String>,
    show_deleted: bool,
    share: sharing::Draft,
    sharing: Option<sharing::Pending>,
    picker: Option<Task<()>>,
    /// The project the page last showed. A different one starts with nothing open.
    seen: Option<String>,
    /// The project whose note is being written, so it is not saved in another.
    note_for: Option<String>,
    /// The project whose instructions are being changed.
    about_for: Option<String>,
    /// A note on its way to this project. Its words stay until it is kept.
    saving_note: Option<(String, u64)>,
    /// Chats moved in while the list is open. They keep their rows.
    moved: Vec<String>,
    row_pressed: Option<std::time::Instant>,
    scroll: gpui_kit::ScrollHandle,
    _events: [Subscription; 3],
}

fn things(count: usize) -> String {
    match count {
        0 => "Nothing added yet".into(),
        1 => "1 thing".into(),
        count => format!("{count} things"),
    }
}

fn chats(count: usize) -> String {
    match count {
        0 => "no chats yet".into(),
        1 => "1 chat".into(),
        count => format!("{count} chats"),
    }
}

/// A chat by name, without its messages.
struct ChatRow {
    id: String,
    title: String,
    updated_at: Timestamp,
    in_project: bool,
    pinned: bool,
    current: bool,
}

struct SavedRow {
    id: String,
    title: String,
    kind: ArtifactKind,
    session_id: String,
}

/// What one drawing of the page needs from the shared state.
struct Shown {
    loaded: bool,
    adding: Option<String>,
    opened: Option<Project>,
    active: Vec<Project>,
    deleted: Vec<Project>,
    /// Chats with something in them, newest first.
    chats: Vec<ChatRow>,
    saved: Vec<SavedRow>,
    last_recording: Option<SavedRecording>,
    recording_notice: Option<String>,
    recordings_loaded: bool,
    reading: BTreeMap<PathBuf, Reading>,
    groups: Vec<sharing::Target>,
    offers: Vec<(String, OfferedProject)>,
    /// What sharing the open project would send.
    share_text: Option<String>,
    preparing_share: bool,
}

impl Shown {
    fn of(shell: &Shell, panel: Panel, filing: bool, cx: &App) -> Self {
        let state = &shell.state;
        let book = &state.projects.book;
        let opened = state.projects.opened();
        let showing_list = opened.is_none() || filing;
        let need_chats = showing_list
            || matches!(
                panel,
                Panel::Closed | Panel::Conversations | Panel::Chats | Panel::Share
            );
        let need_saved = !showing_list && matches!(panel, Panel::Closed | Panel::Share);
        let need_reading = !showing_list && matches!(panel, Panel::Closed | Panel::Sources);
        let need_groups = showing_list || matches!(panel, Panel::Closed | Panel::Share);
        let groups = &shell.groups(cx).project_groups;
        let chats = if need_chats {
            let mut assigned = std::collections::HashSet::new();
            for project in book.all() {
                for chat_id in &project.chats {
                    assigned.insert(chat_id.as_str());
                }
            }
            let mut chats: Vec<_> = state
                .threads
                .iter()
                .filter(|thread| thread.is_active() && !thread.is_untouched_draft())
                .map(|thread| ChatRow {
                    id: thread.id.clone(),
                    title: thread.title.clone(),
                    updated_at: thread.updated_at,
                    pinned: thread.pinned,
                    current: state.session_id == thread.id,
                    in_project: assigned.contains(thread.id.as_str()),
                })
                .collect();
            chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at));
            chats
        } else {
            Vec::new()
        };
        Self {
            loaded: state.projects.loaded,
            adding: state.projects.adding.clone(),
            opened: opened.cloned(),
            active: if showing_list {
                book.active().into_iter().cloned().collect()
            } else {
                Vec::new()
            },
            deleted: if showing_list {
                book.deleted().into_iter().cloned().collect()
            } else {
                Vec::new()
            },
            chats,
            saved: if need_saved {
                state
                    .artifacts
                    .artifacts
                    .iter()
                    .filter(|artifact| {
                        opened.is_some_and(|project| project.includes_artifact(artifact))
                    })
                    .map(|artifact| SavedRow {
                        id: artifact.id.clone(),
                        title: artifact.title.clone(),
                        kind: artifact.kind,
                        session_id: artifact.source.session_id.clone(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            last_recording: if !showing_list && panel == Panel::Closed {
                state
                    .projects
                    .recordings
                    .iter()
                    .find(|r| state.projects.open.as_ref() == Some(&r.project_id))
                    .cloned()
            } else {
                None
            },
            recording_notice: state.projects.recording_notice.clone(),
            recordings_loaded: state.projects.recordings_loaded,
            reading: if need_reading {
                source_statuses(shell)
            } else {
                BTreeMap::new()
            },
            groups: if need_groups {
                groups
                    .iter()
                    .map(|group| sharing::Target::of(group, groups, state.projects.open.as_deref()))
                    .collect()
            } else {
                Vec::new()
            },
            offers: if need_groups {
                groups
                    .iter()
                    .flat_map(|group| {
                        offered_projects(book, &group.me, &group.projects)
                            .into_iter()
                            .map(|offer| (sharing::group_label(group, groups), offer))
                    })
                    .collect()
            } else {
                Vec::new()
            },
            preparing_share: state.projects.preparing_share,
            share_text: if panel == Panel::Share {
                state
                    .projects
                    .share
                    .as_ref()
                    .filter(|(id, _)| state.projects.open.as_ref() == Some(id))
                    .map(|(_, text)| text.clone())
            } else {
                None
            },
        }
    }

    fn chats_of(&self, project: &Project) -> Vec<&ChatRow> {
        self.chats
            .iter()
            .filter(|chat| project.chats.contains(&chat.id))
            .collect()
    }
}

/// Connected folders Sovra has not finished reading.
struct Reading {
    status: IndexStatus,
    paused: bool,
    partial: bool,
}

fn source_statuses(shell: &Shell) -> BTreeMap<PathBuf, Reading> {
    let index = &shell.file_index.state;
    let mut statuses: BTreeMap<_, _> = index
        .roots
        .iter()
        .map(|root| {
            (
                root.path.clone(),
                Reading {
                    status: root.status,
                    paused: root.status == IndexStatus::Pending && !root.auto_refresh,
                    partial: root.status == IndexStatus::Ready
                        && (!root.issues.is_empty()
                            || root.progress.skipped > 0
                            || root.progress.failed > 0),
                },
            )
        })
        .collect();
    statuses.extend(index.root_requests.iter().map(|(path, status)| {
        (
            path.clone(),
            Reading {
                status: *status,
                paused: false,
                partial: false,
            },
        )
    }));
    statuses
}

fn source_icon(kind: SourceKind) -> IconName {
    match kind {
        SourceKind::Folder => IconName::Folder,
        SourceKind::File => IconName::FileText,
        SourceKind::Note => IconName::StickyNote,
    }
}

/// What a note is called: its first line, cut short between words.
use sovra_core::projects::note_title;

fn section_title(id: &'static str, text: &'static str, cx: &App) -> impl IntoElement + use<> {
    div()
        .id(id)
        .test_support()
        .role(Role::Heading)
        .aria_label(text)
        .sovra_text(TextRole::SectionTitle, cx)
        .child(text)
}

fn caption(id: &'static str, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let text = text.into();
    div()
        .id(id)
        .test_support()
        // Text with no role is not read out by a screen reader.
        .role(Role::Note)
        .aria_label(text.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(design::paragraph(text))
        .into_any_element()
}

/// One thing a project can read: its name, whether it is being read, and a
/// switch. On the project's page (`opens`) the name opens it, as a chat's does.
fn source_row(
    shell: WeakEntity<Shell>,
    reading: &BTreeMap<PathBuf, Reading>,
    project: &Project,
    source: &ProjectSource,
    index: usize,
    cx: &App,
) -> impl IntoElement + gpui_kit::ParentElement + use<> {
    let t = design::tokens(cx);
    let label = source.label();
    let root = source.index_path(project);
    let read = root.and_then(|path| reading.get(path));
    let status = read.map(|info| info.status);
    let paused = read.is_some_and(|info| info.paused);
    let reading = if source.on && root.is_none() {
        "Copy missing"
    } else if source.on && paused {
        "Paused"
    } else if source.on && read.is_some_and(|info| info.partial) {
        "Scanned · partial"
    } else {
        source.reading_state(status)
    };
    let busy = !paused && matches!(status, Some(IndexStatus::Scanning | IndexStatus::Pending));
    let retry = matches!(
        status,
        Some(IndexStatus::Cancelled | IndexStatus::Interrupted | IndexStatus::Failed)
    );
    let refresh = if retry { "Try again" } else { "Refresh" };
    let hint = if !source.on {
        "Switch this item on to refresh it"
    } else if root.is_none() {
        "This copy is missing. Add it again."
    } else if busy {
        "Sovra is already reading this"
    } else if source.kind == SourceKind::Folder {
        "Read this folder again"
    } else {
        "Read the project's copies and notes again"
    };
    let (refresh_id, refresh_path) = (project.id.clone(), source.path.clone());
    let (id, path, on) = (project.id.clone(), source.path.clone(), source.on);
    let icon = Icon::new(source_icon(source.kind))
        .small()
        .flex_shrink_0()
        .text_color(t.text_secondary);
    let name = div()
        .flex_1()
        .min_w_0()
        .truncate()
        .sovra_text(TextRole::Body, cx)
        .when(!source.on, |name| name.text_color(t.text_secondary))
        .child(label.clone());
    h_flex()
        .id(("project-source", index))
        .test_support()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .child({
            let path = source.path.clone();
            let view = shell.clone();
            let project_id = project.id.clone();
            design::button(("project-source-open", index), "", cx)
                .ghost()
                .flex_1()
                .min_w_0()
                .justify_start()
                .disabled(!source.on)
                .accessibility_label(format!("Open {label}"))
                .tooltip(if source.on {
                    "Read in this project"
                } else {
                    "Switch this item on to read it"
                })
                .child(icon)
                .child(name.text_left())
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |shell, cx| {
                        shell.read_project_source(&project_id, &path, cx);
                    });
                })
                .into_any_element()
        })
        .child(
            div()
                .id(("project-source-status", index))
                .test_support()
                .role(Role::Status)
                .aria_label(format!("{label} · {reading}"))
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(reading),
        )
        .child(
            design::button(
                ("project-source-refresh", index),
                if retry && source.on { refresh } else { "" },
                cx,
            )
            .ghost()
            .xsmall()
            .icon(IconName::RefreshCw)
            .min_h(t.layout.compact_control_height)
            .accessibility_label(format!("{refresh} {label}"))
            .disabled(!source.on || busy || root.is_none())
            .tooltip(hint)
            .on_click(move |_, _, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.refresh_project_source(
                        refresh_id.clone(),
                        refresh_path.clone(),
                        false,
                        cx,
                    );
                });
            }),
        )
        .child(
            Switch::new(("project-source-on", index))
                .checked(on)
                .small()
                .accessibility_label(format!("Use {label} in this project's chats"))
                .tooltip(if on {
                    "Stop using this in answers"
                } else {
                    "Use this in answers"
                })
                .on_click(move |on: &bool, _, cx: &mut App| {
                    send(
                        ProjectCommand::SetSourceOn {
                            id: id.clone(),
                            path: path.clone(),
                            on: *on,
                        },
                        cx,
                    );
                }),
        )
}

fn send(command: ProjectCommand, cx: &mut App) {
    if let Err(error) = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::Projects(command))
    {
        tracing::warn!(%error, "a project change was not sent");
    }
}

/// Above the message box of a chat in a project: which project, and what the
/// answer can use. Nothing at all in an ordinary chat.
pub(crate) fn composer_strip(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let project = shell.state.chat_project().filter(|p| p.is_active())?;
    let using = match project.in_use() {
        0 if project.sources.is_empty() => "Add files or notes".to_owned(),
        0 => "File sources are off".to_owned(),
        count => format!("{count} switched on"),
    };
    let add_id = project.id.clone();
    let adding = shell.state.projects.adding.as_ref() == Some(&project.id);
    // A file dropped on this chat is answered here, where the person is looking.
    let notice = shell
        .state
        .projects
        .notice
        .clone()
        .filter(|_| shell.project_drop.as_ref() == Some(&project.id));
    let bar = h_flex()
        .id("chat-project-strip")
        .test_support()
        .aria_label(format!("In the project {}. {using}", project.name))
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.compact)
        .child(
            design::button("chat-project-using", using, cx)
                .ghost()
                .xsmall()
                .min_h(t.layout.compact_control_height)
                .icon(IconName::Folder)
                .min_w_0()
                .tooltip("Choose what Sovra reads for its answers here")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let nothing_yet = shell
                        .state
                        .chat_project()
                        .is_some_and(|project| project.sources.is_empty());
                    if nothing_yet {
                        shell.open_project_adding(&add_id, cx);
                    } else {
                        shell.open_project_sources(cx);
                    }
                })),
        )
        .child(div().flex_1().min_w_0())
        .child(
            design::button("chat-project-help", "Help", cx)
                .ghost()
                .xsmall()
                .min_h(t.layout.compact_control_height)
                .accessibility_label("Project help")
                .tooltip("Project help")
                .on_click(cx.listener(|shell, _, window, cx| shell.project_chat_help(window, cx))),
        );
    Some(
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .children(notice.map(|message| {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        design::announced(
                            div()
                                .id("chat-project-notice")
                                .test_support()
                                .role(Role::Status)
                                .aria_label(message.clone()),
                        )
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .child(design::paragraph(message)),
                    )
                    .child(
                        design::button("chat-project-notice-close", "OK", cx)
                            .ghost()
                            .xsmall()
                            .flex_shrink_0()
                            .on_click(cx.listener(|shell, _, _, cx| {
                                shell.state.projects.notice = None;
                                shell.project_drop = None;
                                cx.notify();
                            })),
                    )
            }))
            .when(!shell.short_window, |view| view.child(bar))
            .when(adding, |view| {
                view.child(caption("chat-project-adding", "Adding to the project…", cx))
            })
            .into_any_element(),
    )
}

/// Puts words in a box with the cursor after them, so typing carries on
/// from the end instead of landing in front.
fn fill(input: &mut InputState, text: String, window: &mut Window, cx: &mut Context<InputState>) {
    let end = text.len();
    input.set_value(text, window, cx);
    input.set_selected_range(end..end, cx);
}

impl ProjectsView {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name =
            cx.new(|cx| InputState::new(window, cx).placeholder("For example: Kitchen refit"));
        let rename = input("", window, cx);
        let find_chat =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search project chats"));
        let events = [
            cx.subscribe_in(&find_chat, window, |_, _, _: &InputEvent, _, cx| {
                cx.notify();
            }),
            cx.subscribe_in(&name, window, |view, _, event, _, cx| match event {
                InputEvent::PressEnter { .. } => view.create(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&rename, window, |view, _, event, _, cx| match event {
                InputEvent::PressEnter { .. } => view.save_name(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        Self {
            shell,
            name,
            rename,
            find_chat,
            library: library::Library::new(window, cx),
            about: textarea("", window, cx),
            note: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 10)
                    .placeholder("Write or paste anything Sovra should know here")
            }),
            more: false,
            panel: Panel::Closed,
            board: board::BoardState::default(),
            reader: reader::Reader::default(),
            meetings: meetings::MeetingsState::default(),
            recording_source: RecordingSource::Microphone,
            creating: None,
            page_focus: cx.focus_handle(),
            focus: PageFocus::Kept,
            panel_shown: Panel::Closed,
            filing: None,
            show_deleted: false,
            share: sharing::Draft::default(),
            sharing: None,
            picker: None,
            seen: None,
            note_for: None,
            about_for: None,
            saving_note: None,
            moved: Vec::new(),
            row_pressed: None,
            scroll: gpui_kit::ScrollHandle::new(),
            _events: events,
        }
    }

    pub(crate) fn filing_chat(&self) -> bool {
        self.filing.is_some()
    }

    pub(crate) fn sources_now(&mut self, cx: &mut Context<Self>) {
        self.panel = Panel::Sources;
        self.focus = PageFocus::Wanted;
        cx.notify();
    }

    pub(crate) fn agents_now(&mut self, cx: &mut Context<Self>) {
        self.panel = Panel::Agents;
        self.more = false;
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    /// Back to a quiet page: nothing open, scrolled to the top.
    pub(crate) fn settle(&mut self, cx: &mut Context<Self>) {
        self.reader.clear();
        self.panel = Panel::Closed;
        self.more = false;
        self.moved.clear();
        self.filing = None;
        self.meetings.picking = false;
        self.focus = PageFocus::Wanted;
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    pub(crate) fn board_now(&mut self, id: &str, cx: &mut Context<Self>) {
        self.seen = Some(id.to_owned());
        self.board.archived = false;
        self.panel = Panel::Board;
        cx.notify();
    }

    pub(crate) fn add_now(&mut self, id: &str, cx: &mut Context<Self>) {
        self.seen = Some(id.to_owned());
        self.panel = Panel::Add;
        cx.notify();
    }

    /// The person is choosing a project for this chat.
    pub(crate) fn file_chat(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.filing = Some(session_id.to_owned());
        self.type_name(window, cx);
    }

    /// Puts the cursor in the new project's name.
    pub(crate) fn type_name(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// `/projects kitchen refit` fills the name in; pressing Create stays the person's step.
    pub(crate) fn suggest_name(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |input, cx| {
            fill(input, name.to_owned(), window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        if name.is_empty() || self.creating.is_some() {
            return;
        }
        let chat = self.filing.clone();
        let id = shell.update(cx, |shell, cx| {
            let id = shell.state.fresh_project_id();
            shell.state.projects.open = Some(id.clone());
            shell.state.projects.notice = None;
            send(
                ProjectCommand::Create {
                    id: id.clone(),
                    name,
                    chat,
                },
                cx,
            );
            id
        });
        self.creating = Some(id);
        cx.notify();
    }

    fn rename_project(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.rename.update(cx, |state, cx| {
            fill(state, name, window, cx);
            state.focus(window, cx);
        });
        self.toggle(Panel::Name, cx);
    }

    fn save_name(&mut self, cx: &mut Context<Self>) {
        let name = self.rename.read(cx).value().trim().to_owned();
        let Some(id) = self.open_id(cx) else {
            return;
        };
        if name.is_empty() {
            return;
        }
        if name.chars().count() > MAX_PROJECT_NAME {
            // The typed name stays to be shortened.
            self.say(
                format!("Use a name of at most {MAX_PROJECT_NAME} characters."),
                cx,
            );
            return;
        }
        send(ProjectCommand::Rename { id, name }, cx);
        self.panel = Panel::Closed;
        cx.notify();
    }

    fn say(&self, message: String, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.upgrade() {
            shell.update(cx, |shell, cx| {
                shell.state.projects.notice = Some(message);
                shell.refresh(cx);
            });
        }
    }

    /// Whether a press on a row that then goes away should count.
    fn row_press(&mut self) -> bool {
        let now = std::time::Instant::now();
        let counts = self
            .row_pressed
            .is_none_or(|at| now.duration_since(at) > ROW_PAUSE);
        if counts {
            self.row_pressed = Some(now);
        }
        counts
    }

    /// Opens the note box. Words written for another project do not follow.
    fn write_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.open_id(cx);
        let other = self.note_for != id;
        self.note.update(cx, |note, cx| {
            if other {
                note.set_value("", window, cx);
            }
            note.focus(window, cx);
        });
        self.note_for = id;
        self.toggle(Panel::Note, cx);
    }

    /// Opens the instructions. What was being typed for this project is kept
    /// when another panel was opened in between.
    fn write_about(&mut self, about: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.open_id(cx);
        let keep = id.is_some() && self.about_for == id;
        self.about.update(cx, |state, cx| {
            if !keep {
                // The cursor goes after the words, as `fill` does for a one-line box.
                let end = about.len();
                state.set_value(about, window, cx);
                state.set_selected_range(end..end, cx);
            }
            state.focus(window, cx);
        });
        self.about_for = id;
        self.toggle(Panel::About, cx);
    }

    fn save_about(&mut self, cx: &mut Context<Self>) {
        let about = self.about.read(cx).value().to_string();
        let Some(id) = self.open_id(cx) else {
            return;
        };
        if about.chars().count() > MAX_PROJECT_ABOUT {
            self.say(
                format!(
                    "Use at most {MAX_PROJECT_ABOUT} characters, or add a note for longer text."
                ),
                cx,
            );
            return;
        }
        send(ProjectCommand::SetAbout { id, about }, cx);
        self.about_for = None;
        self.panel = Panel::Closed;
        cx.notify();
    }

    fn open_id(&self, cx: &App) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        shell.state.projects.opened().map(|p| p.id.clone())
    }

    pub(crate) fn close_open_panel(&mut self, cx: &mut Context<Self>) -> bool {
        if self.panel == Panel::Closed && !self.more {
            return false;
        }
        if self.panel == Panel::Reader {
            self.reader.clear();
        }
        // What was typed stays for the next time the panel opens.
        self.panel = Panel::Closed;
        self.more = false;
        self.moved.clear();
        cx.notify();
        true
    }

    fn toggle(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.more = false;
        self.moved.clear();
        let next = if self.panel == panel {
            Panel::Closed
        } else {
            panel
        };
        if self.panel == Panel::Reader && next != Panel::Reader {
            self.reader.clear();
        }
        self.panel = next;
        if !matches!(
            next,
            Panel::Closed | Panel::Name | Panel::About | Panel::Note
        ) {
            self.focus = PageFocus::Wanted;
        }
        cx.notify();
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let (Some(shell), Some(id)) = (self.shell.upgrade(), self.open_id(cx)) {
            shell.update(cx, |shell, cx| shell.add_to_project(&id, paths, cx));
            self.panel = Panel::Closed;
            cx.notify();
        }
    }

    fn choose(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.open_id(cx) else {
            return;
        };
        if crate::remote_control_view::is_remote_input(cx) {
            self.say(
                if folder {
                    "Choose a folder on this computer, or write a note instead."
                } else {
                    "Choose files on this computer, or write a note instead."
                }
                .into(),
                cx,
            );
            return;
        }
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: true,
            prompt: Some("Add to project".into()),
        });
        self.picker = Some(cx.spawn_in(window, async move |this, cx| {
            let chosen = selection.await;
            let _ = this.update(cx, |view, cx| {
                let Some(shell) = view.shell.upgrade() else {
                    return;
                };
                match chosen {
                    // The project that was open when the picker opened, even if
                    // another one is on screen by now.
                    Ok(Ok(Some(paths))) => {
                        shell.update(cx, |shell, cx| shell.add_to_project(&project, paths, cx));
                        view.panel = Panel::Closed;
                    }
                    Ok(Ok(None)) => {}
                    _ => shell.update(cx, |shell, cx| {
                        shell.state.projects.notice = Some(
                            "The file picker couldn't open. Drag the files onto this page instead."
                                .into(),
                        );
                        shell.refresh(cx);
                    }),
                }
                cx.notify();
            });
        }));
    }

    fn save_note(&mut self, cx: &mut Context<Self>) {
        let text = self.note.read(cx).value().to_string();
        let (Some(shell), Some(id)) = (self.shell.upgrade(), self.open_id(cx)) else {
            return;
        };
        if text.trim().is_empty() {
            shell.update(cx, |shell, cx| {
                shell.state.projects.notice = Some("Write something in the note first.".into());
                shell.refresh(cx);
            });
            return;
        }
        if text.chars().count() > MAX_PROJECT_NOTE {
            self.say(
                "This note is too long. Save it as a file and add that.".into(),
                cx,
            );
            return;
        }
        let title = note_title(&text);
        // The answer to this note is the next one counted for this project.
        let answered = shell.read(cx).state.projects.note_answers;
        self.saving_note = Some((id.clone(), answered));
        shell.update(cx, |shell, _| {
            shell.state.projects.adding = Some(id.clone());
            shell.state.projects.notice = None;
        });
        send(ProjectCommand::AddNote { id, title, text }, cx);
        self.panel = Panel::Closed;
        cx.notify();
    }

    fn list(&self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let (projects, deleted) = (&shown.active, &shown.deleted);
        let filing = self
            .filing
            .as_ref()
            .and_then(|id| shown.chats.iter().find(|chat| chat.id == *id));
        let now = wall_time();
        let typed = !self.name.read(cx).value().trim().is_empty();
        let mut page = v_flex().w_full().min_w_0().gap(t.space.large);
        page = match filing {
            Some(thread) => page.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(design::page_header(
                        "Put this chat in a project",
                        format!(
                            "“{}” moves with everything said in it. Only that project's chats can use what was said.",
                            thread.title
                        ),
                        cx,
                    ))
                    .child(
                        h_flex().child(
                            design::button("project-filing-cancel", "Cancel", cx).on_click(
                                cx.listener(|view, _, _, cx| view.settle(cx)),
                            ),
                        ),
                    ),
            ),
            None if self.meetings.picking => page.child(design::page_header(
                "Meetings",
                "Choose a project for your meetings or start a new project.",
                cx,
            )),
            None => page.child(design::page_header(
                "Projects",
                "Keep the chats, files and notes for one thing together. What you say in a project stays in it.",
                cx,
            )),
        };
        page = page.child(
            v_flex()
                .id("project-create-form")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::Matte, cx)
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .child("What are you working on?"),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            div().flex_1().min_w(t.layout.card_min_width).child(
                                Input::new(&self.name)
                                    .id("project-name-input")
                                    .aria_label("Project name"),
                            ),
                        )
                        .child(
                            design::primary_button("project-create", "Create project", cx)
                                .disabled(!typed || self.creating.is_some())
                                .on_click(cx.listener(|view, _, _, cx| view.create(cx))),
                        ),
                ),
        );
        if !shown.loaded {
            page = page.child(caption("projects-loading", "Opening your projects…", cx));
        } else if projects.is_empty() && filing.is_none() {
            page = page.child(caption(
                "projects-empty",
                "Try one for a trip, a course, a client or a room you are redoing. A name is all it needs; you can add files whenever you like.",
                cx,
            ));
        }
        page = page.child(
            v_flex()
                .id("projects-list")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .children(projects.iter().enumerate().map(|(index, project)| {
                    let id = project.id.clone();
                    let details = format!(
                        "{} · {} · {}",
                        if project.meetings.is_empty() {
                            things(project.sources.len())
                        } else {
                            format!(
                                "{} · {}",
                                meetings::count(project.meetings.len()),
                                things(project.sources.len())
                            )
                        },
                        chats(match shown.chats_of(project).len() {
                            // Older chats are loaded when the project opens.
                            0 => project.chats.len(),
                            loaded => loaded,
                        }),
                        format_relative_time(project.updated_at, now)
                    );
                    design::button(("project-card", index), "", cx)
                        .ghost()
                        .accessibility_label(if filing.is_some() {
                            format!("Move the chat to {}", project.name)
                        } else if self.meetings.picking {
                            format!("Open meetings for {}", project.name)
                        } else {
                            format!("Open the project {}", project.name)
                        })
                        .w_full()
                        .h_auto()
                        .p(t.space.medium)
                        .items_center()
                        .justify_start()
                        .gap(t.space.medium)
                        .sovra_surface(Surface::Matte, cx)
                        .child(
                            Icon::new(IconName::Folder)
                                .flex_shrink_0()
                                .text_color(cx.theme().link),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .items_start()
                                .gap(t.space.hair)
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_left()
                                        .sovra_text(TextRole::SectionTitle, cx)
                                        .child(project.name.clone()),
                                )
                                .child(
                                    div()
                                        .id(("project-card-details", index))
                                        .test_support()
                                        .role(Role::Note)
                                        .aria_label(details.clone())
                                        .w_full()
                                        .truncate()
                                        .text_left()
                                        .sovra_text(TextRole::Caption, cx)
                                        .text_color(t.text_secondary)
                                        .child(details),
                                ),
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let moving = view.filing.take();
                            if let Some(shell) = view.shell.upgrade() {
                                if let Some(session_id) = moving {
                                    send(
                                        ProjectCommand::AddChat {
                                            id: id.clone(),
                                            session_id,
                                        },
                                        cx,
                                    );
                                }
                                shell.update(cx, |shell, cx| shell.show_project(&id, cx));
                                let picking = view.meetings.picking;
                                view.settle(cx);
                                if picking {
                                    view.meetings_now(&id, cx);
                                }
                            }
                        }))
                })),
        );
        let offered: Vec<_> = shown
            .offers
            .iter()
            .filter(|(_, offer)| offer.joined.is_none())
            .collect();
        if !offered.is_empty() && filing.is_none() {
            page =
                page.child(
                    v_flex()
                        .id("projects-offered")
                        .test_support()
                        .w_full()
                        .gap(t.space.small)
                        .child(section_title(
                            "projects-offered-title",
                            "Shared with you",
                            cx,
                        ))
                        .children(offered.into_iter().enumerate().map(
                            |(index, (group, offer))| {
                                let offer = offer.clone();
                                let offered_text =
                                    format!("{}, from {} in {}", offer.name, offer.by, group);
                                h_flex()
                                    .id(("project-offered-row", index))
                                    .test_support()
                                    .w_full()
                                    .min_w_0()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(t.space.small)
                                    .p(t.space.medium)
                                    .sovra_surface(Surface::Matte, cx)
                                    .child(
                                        div()
                                            .id(("project-offered-text", index))
                                            .test_support()
                                            .role(Role::Note)
                                            .aria_label(offered_text.clone())
                                            .flex_1()
                                            .min_w(t.layout.card_min_width)
                                            .sovra_text(TextRole::Body, cx)
                                            .child(design::paragraph(offered_text)),
                                    )
                                    .child(
                                        design::button(
                                            ("project-join", index),
                                            "Add to my projects",
                                            cx,
                                        )
                                        .small()
                                        .accessibility_label(format!(
                                            "Add {} to my projects",
                                            offer.name
                                        ))
                                        .on_click(
                                            cx.listener(move |view, _, _, cx| {
                                                view.join(&offer, cx);
                                            }),
                                        ),
                                    )
                            },
                        )),
                );
        }
        if !deleted.is_empty() && filing.is_none() {
            page = page.child(
                h_flex().child(
                    design::button(
                        "projects-deleted",
                        format!("Recently deleted ({})", deleted.len()),
                        cx,
                    )
                    .ghost()
                    .small()
                    .icon(if self.show_deleted {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .toggled(self.show_deleted)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.show_deleted = !view.show_deleted;
                        cx.notify();
                    })),
                ),
            );
            if self.show_deleted {
                page = page.child(v_flex().w_full().gap(t.space.small).children(
                    deleted.iter().enumerate().map(|(index, project)| {
                        let id = project.id.clone();
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .gap(t.space.small)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Body, cx)
                                    .child(project.name.clone()),
                            )
                            .child(
                                design::button(("project-restore", index), "Restore", cx)
                                    .small()
                                    .accessibility_label(format!("Restore {}", project.name))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if view.row_press() {
                                            send(ProjectCommand::Restore { id: id.clone() }, cx);
                                        }
                                    })),
                            )
                    }),
                ));
            }
        }
        page.into_any_element()
    }

    fn add_panel(cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("project-add-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("project-add-files", "Files", cx)
                            .icon(IconName::FileText)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.choose(false, window, cx);
                            })),
                    )
                    .child(
                        design::button("project-add-folder", "Folder", cx)
                            .icon(IconName::Folder)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.choose(true, window, cx);
                            })),
                    )
                    .child(
                        design::button("project-add-note", "Write a note", cx)
                            .icon(IconName::StickyNote)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.write_note(window, cx);
                            })),
                    )
                    .child(
                        design::button("project-add-code", "Coding project", cx)
                            .icon(IconName::Code)
                            .on_click(cx.listener(|view, _, _, cx| view.list_code(cx))),
                    )
                    .child(
                        design::button("project-add-chat", "A chat you already had", cx)
                            .icon(IconName::MessageCircle)
                            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Chats, cx))),
                    ),
            )
            .child(caption(
                "project-add-help",
                "You can also drag files and folders onto this page. Files are copied into the project. Folders stay where they are, and Sovra keeps up with changes in them.",
                cx,
            ))
            .into_any_element()
    }

    fn note_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("project-note-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .id("project-note-text")
                    .test_support()
                    .w_full()
                    .child(Textarea::new(&self.note).aria_label("Note")),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("project-note-save", "Save note", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.save_note(cx))),
                    )
                    .child(
                        design::button("project-note-cancel", "Cancel", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Note, cx))),
                    ),
            )
            .into_any_element()
    }

    /// Chats in no project, newest first. One press moves one in.
    fn chats_panel(&self, shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let offered: Vec<_> = shown
            .chats
            .iter()
            .filter(|chat| !chat.in_project || self.moved.contains(&chat.id))
            .take(OFFERED_CHATS)
            .collect();
        let none = offered.is_empty();
        v_flex()
            .id("project-chats-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(caption(
                "project-chats-help",
                if none {
                    "There are no other chats to add."
                } else {
                    "Choose a chat to move here. Only this project's chats can use what was said in it. For an older chat, open it and press Put in a project."
                },
                cx,
            ))
            .children(offered.into_iter().enumerate().map(|(index, thread)| {
                let (id, session_id) = (project.id.clone(), thread.id.clone());
                // Ticked once it really is here; a refused move can be tried again.
                let moved = thread.in_project && self.moved.contains(&thread.id);
                design::button(("project-offer-chat", index), "", cx)
                    .ghost()
                    .w_full()
                    .justify_start()
                    .disabled(moved)
                    .accessibility_label(if moved {
                        format!("Moved {} here", thread.title)
                    } else {
                        format!("Move {} here", thread.title)
                    })
                    .child(
                        Icon::new(if moved { IconName::Check } else { IconName::Plus })
                            .xsmall()
                            .flex_shrink_0()
                            .text_color(t.text_secondary),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_left().child(thread.title.clone()))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.moved.push(session_id.clone());
                        send(
                            ProjectCommand::AddChat {
                                id: id.clone(),
                                session_id: session_id.clone(),
                            },
                            cx,
                        );
                        cx.notify();
                    }))
            }))
            .child(
                h_flex().child(
                    design::button("project-chats-done", "Done", cx)
                        .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Chats, cx))),
                ),
            )
            .into_any_element()
    }

    fn header(&self, shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let delete_key = PendingDelete::project(&project.id);
        let armed = PendingDelete::is(cx, &delete_key);
        let delete_id = project.id.clone();
        let (old_name, old_about) = (project.name.clone(), project.about.clone());
        let adding = shown.adding.as_deref() == Some(&project.id);
        let name = if self.panel == Panel::Name {
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    div().flex_1().min_w(t.layout.card_min_width).child(
                        Input::new(&self.rename)
                            .id("project-rename-input")
                            .aria_label("Project name"),
                    ),
                )
                .child(
                    design::button("project-rename-save", "Save", cx)
                        .disabled(self.rename.read(cx).value().trim().is_empty())
                        .on_click(cx.listener(|view, _, _, cx| view.save_name(cx))),
                )
                .child(
                    design::button("project-rename-cancel", "Cancel", cx)
                        .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Name, cx))),
                )
                .into_any_element()
        } else {
            div().into_any_element()
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .when(self.panel == Panel::Name, |header| header.child(name))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.compact)
                    .child(
                        design::button("project-overview", "Overview", cx)
                            .small()
                            .ghost()
                            .selected(self.panel == Panel::Closed)
                            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Closed, cx))),
                    )
                    .child(
                        design::button("project-history", "Chats", cx)
                            .small()
                            .ghost()
                            .selected(self.panel == Panel::Conversations)
                            .toggled(self.panel == Panel::Conversations)
                            .on_click(
                                cx.listener(|view, _, _, cx| view.toggle(Panel::Conversations, cx)),
                            ),
                    )
                    .child(
                        design::button("project-context", "Context", cx)
                            .small()
                            .ghost()
                            .tooltip("Files, folders and project notes")
                            .selected(
                                self.panel == Panel::Sources
                                    || (self.panel == Panel::Reader && !self.reader.library),
                            )
                            .toggled(
                                self.panel == Panel::Sources
                                    || (self.panel == Panel::Reader && !self.reader.library),
                            )
                            .on_click(
                                cx.listener(|view, _, _, cx| view.toggle(Panel::Sources, cx)),
                            ),
                    )
                    .child(
                        design::button("project-saved-tab", "Artifacts", cx)
                            .small()
                            .ghost()
                            .tooltip("Recordings, files, notes, meetings and saved work")
                            .selected(
                                self.panel == Panel::Saved
                                    || (self.panel == Panel::Reader && self.reader.library),
                            )
                            .toggled(
                                self.panel == Panel::Saved
                                    || (self.panel == Panel::Reader && self.reader.library),
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Saved, cx))),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.compact)
                    .child(self.board_button(project, cx))
                    .child(self.meetings_button(project, cx))
                    .when(
                        self.shell
                            .upgrade()
                            .is_some_and(|s| s.read(cx).compact_project_header()),
                        |row| {
                            row.child(
                                design::button("project-agents", "Agents", cx)
                                    .ghost()
                                    .small()
                                    .icon(IconName::Bot)
                                    .selected(self.panel == Panel::Agents)
                                    .toggled(self.panel == Panel::Agents)
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.toggle(Panel::Agents, cx);
                                    })),
                            )
                        },
                    )
                    .child(
                        design::button("project-record", "Record", cx)
                            .ghost()
                            .small()
                            .icon(IconName::Video)
                            .tooltip("Choose what to record for this project")
                            .selected(self.panel == Panel::Record)
                            .toggled(self.panel == Panel::Record)
                            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Record, cx))),
                    )
                    .child(
                        design::button("project-add", if adding { "Adding…" } else { "Add" }, cx)
                            .ghost()
                            .small()
                            .icon(IconName::Paperclip)
                            .tooltip("Add files, a folder, a note or a chat")
                            .selected(self.panel == Panel::Add)
                            // A screen reader says whether what it opens is showing.
                            .toggled(self.panel == Panel::Add)
                            .disabled(adding)
                            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Add, cx))),
                    )
                    .child({
                        design::button(
                            "project-share",
                            if shown.groups.iter().any(|group| group.mine.is_some()) {
                                "Shared"
                            } else {
                                "Share"
                            },
                            cx,
                        )
                        .ghost()
                        .small()
                        .icon(IconName::Users)
                        .tooltip("Share this project with your group")
                        .selected(self.panel == Panel::Share)
                        // A screen reader says whether what it opens is showing.
                        .toggled(self.panel == Panel::Share)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.reset_share(cx);
                            view.toggle(Panel::Share, cx);
                        }))
                    })
                    .child(
                        design::button("project-more", "More", cx)
                            .small()
                            .ghost()
                            .icon(if self.more {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .selected(self.more)
                            .toggled(self.more)
                            .tooltip("Rename, instructions and delete")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.more = !view.more;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.more, |header| {
                header.child(
                    h_flex()
                        .id("project-more-actions")
                        .test_support()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                    .child(
                        design::button("project-rename", "Rename", cx)
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.rename_project(old_name.clone(), window, cx);
                            })),
                    )
                    .child(
                        design::button("project-about", "Instructions", cx)
                            .ghost()
                            .small()
                            .tooltip("What every chat in this project should know")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.write_about(old_about.clone(), window, cx);
                            })),
                    )
                    .child(
                        design::button(
                            "project-delete",
                            if armed { "Delete project?" } else { "Delete" },
                            cx,
                        )
                        .ghost()
                        .small()
                        .tooltip(if armed {
                            "Click again to delete. You can restore it under Recently deleted."
                        } else {
                            "Put this project and its chats away. Your own folders are not touched."
                        })
                        .when(armed, |button| button.text_color(cx.theme().danger))
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                if let Some(shell) = view.shell.upgrade() {
                                    let id = delete_id.clone();
                                    shell.update(cx, |shell, cx| {
                                        shell.request_delete_project(&id, window, cx);
                                    });
                                }
                                cx.notify();
                            },
                        )),
                    )
                )
            })
            .into_any_element()
    }

    /// Adds a project from the group, or brings this computer's copy up to date.
    fn join(&self, offer: &OfferedProject, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let (id, by, name, shared) = (
            offer.joined.clone(),
            offer.by.clone(),
            offer.name.clone(),
            offer.id,
        );
        shell.update(cx, |shell, cx| {
            let Some(text) = shell
                .groups(cx)
                .project_groups
                .iter()
                .flat_map(|group| &group.projects)
                .find(|item| item.id == shared && item.is_latest())
                .map(|item| item.content.to_string())
            else {
                return;
            };
            let id = id.unwrap_or_else(|| shell.state.fresh_project_id());
            shell.state.projects.notice = None;
            shell.state.projects.open = Some(id.clone());
            send(
                ProjectCommand::Join {
                    id,
                    name,
                    by,
                    shared: shared.to_hex(),
                    text,
                },
                cx,
            );
            shell.refresh(cx);
        });
    }

    fn about_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("project-about-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(caption(
                "project-about-help",
                "Anything every chat here should know. For example: “The budget is 8,000 and the builder is called Sam.”",
                cx,
            ))
            .child(
                div().id("project-about-text").test_support().w_full().child(Textarea::new(&self.about).aria_label("Instructions for this project")),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("project-about-save", "Save", cx).on_click(
                            cx.listener(|view, _, _, cx| view.save_about(cx)),
                        ),
                    )
                    .child(
                        design::button("project-about-cancel", "Cancel", cx)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.about_for = None;
                                view.toggle(Panel::About, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn sources(&self, shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("project-sources")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(section_title(
                "project-sources-title",
                "What Sovra can use here",
                cx,
            ))
            .children(
                project
                    .sources
                    .iter()
                    .enumerate()
                    .map(|(index, source)| {
                        let label = source.label();
                        let key = PendingDelete::project_thing(&project.id, &source.path);
                        let armed = PendingDelete::is(cx, &key);
                        let (id, path) = (project.id.clone(), source.path.clone());
                        source_row(self.shell.clone(),&shown.reading, project, source, index, cx).child(
                            design::button(
                                ("project-source-remove", index),
                                if armed { "Remove?" } else { "" },
                                cx,
                            )
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .min_h(t.layout.compact_control_height)
                            .accessibility_label(if armed {
                                format!("Click again to remove {label}")
                            } else {
                                format!("Remove {label}")
                            })
                            .tooltip(match source.kind {
                                SourceKind::Folder => {
                                    "Take this out of the project. The folder itself is not touched."
                                }
                                SourceKind::File => {
                                    "Take this copy out of the project. Your own file is not touched."
                                }
                                SourceKind::Note => "Take this note out of the project.",
                            })
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if let Some(shell) = view.shell.upgrade() {
                                    shell.update(cx, |shell, cx| {
                                        shell.request_remove_project_thing(&id, &path, cx);
                                    });
                                }
                                cx.notify();
                            })),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
            .into_any_element()
    }

    fn chat_rows(&self, mut chats: Vec<&ChatRow>, cx: &Context<Self>) -> AnyElement {
        let history = self.panel == Panel::Conversations;
        let shell = self.shell.upgrade();
        let rename = shell.as_ref().and_then(|s| {
            let shell = s.read(cx);
            Some((
                shell.state.renaming_thread_id.clone()?,
                shell.rename_thread_input.clone(),
            ))
        });
        chats.sort_by_key(|row| !row.pinned);
        if history {
            let filter = self.find_chat.read(cx).value().trim().to_lowercase();
            chats.retain(|row| row.title.to_lowercase().contains(&filter));
        }
        let t = design::tokens(cx);
        let now = wall_time();
        v_flex()
                    .id("project-chats")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(section_title("project-chats-title", "Chats", cx))
                    .when(history, |list| list.child(Input::new(&self.find_chat).id("project-find-chat").aria_label("Search project chats")))
                    .when(chats.is_empty(), |list| list.child(caption("project-no-match","No chats match this search.",cx)))
                    .children(chats.into_iter().enumerate().map(|(index, thread)| {
                        let (pin_id, rename_id) = (thread.id.clone(), thread.id.clone());
                        if let Some((_,input)) = rename.as_ref().filter(|(id,_)| *id == thread.id) {
                            return h_flex().w_full().min_w_0().flex_wrap().gap(t.space.compact)
                                .child(div().min_w_0().flex_1().child(Input::new(input).id("project-rename-chat-input").aria_label("Chat title")))
                                .child(design::button("project-rename-chat-save","Save",cx).small()
                                    .on_click(cx.listener(move |view,_,_,cx|{
                                        let _ = view.shell.update(cx, |shell,cx| shell.commit_rename_thread(&rename_id,cx));
                                    })))
                                .child(design::button("project-rename-chat-cancel","Cancel",cx).ghost().small()
                                    .on_click(cx.listener(|view,_,_,cx|{
                                        let _ = view.shell.update(cx, Shell::cancel_rename_thread);
                                    })));
                        }
                        let (open_id, remove_id) = (thread.id.clone(), thread.id.clone());
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(t.space.compact)
                            .child(
                                design::button(("project-chat", index), "", cx)
                                    .ghost().selected(thread.current)
                                    .flex_1()
                                    .min_w_0()
                                    .justify_start()
                                    .accessibility_label(format!("Open {}", thread.title))
                                    .child(
                                        Icon::new(IconName::MessageCircle)
                                            .small()
                                            .flex_shrink_0()
                                            .text_color(t.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_left()
                                            .child(thread.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .sovra_text(TextRole::Caption, cx)
                                            .text_color(t.text_secondary)
                                            .child(format_relative_time(thread.updated_at, now)),
                                    )
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if let Some(shell) = view.shell.upgrade() {
                                            let id = open_id.clone();
                                            shell.update(cx, |shell, cx| {
                                                shell.select_thread(&id, cx);
                                            });
                                        }
                                    })),
                            )
                            .when(history, |row| row
                                .child(design::button(("project-chat-pin",index),"",cx).ghost().xsmall().icon(IconName::Pin)
                                    .selected(thread.pinned).accessibility_label(format!("{} {}",if thread.pinned {"Unpin"} else {"Pin"},thread.title))
                                    .tooltip(if thread.pinned {"Unpin"} else {"Pin to top"})
                                    .on_click(cx.listener(move |view,_,_,cx| {
                                        let _ = view.shell.update(cx,|shell,cx|shell.toggle_thread_pin(&pin_id,cx));
                                    })))
                                .child(design::button(("project-chat-rename",index),"",cx).ghost().xsmall().icon(IconName::Pencil)
                                    .accessibility_label(format!("Rename {}",thread.title)).tooltip("Rename chat")
                                    .on_click(cx.listener(move |view,_,window,cx| {
                                        let _ = view.shell.update(cx,|shell,cx|shell.begin_rename_thread(&rename_id,window,cx));
                                    }))))
                            .child(
                                design::button(("project-chat-out", index), "", cx)
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .min_h(t.layout.compact_control_height)
                                    .accessibility_label(format!(
                                        "Take {} out of this project",
                                        thread.title
                                    ))
                                    .tooltip("Take this chat out of the project. It is kept, and your other chats can then use what was said in it.")
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if view.row_press() {
                                            send(
                                                ProjectCommand::RemoveChat {
                                                    session_id: remove_id.clone(),
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            )
                    }))
        .into_any_element()
    }

    fn detail(&self, shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let chats = shown.chats_of(project);
        let nothing = project.sources.is_empty()
            && chats.is_empty()
            && shown.saved.is_empty()
            && shown.last_recording.is_none()
            && project.code_projects.is_empty()
            && project.meetings.is_empty();
        let mut page = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.large)
            .child(self.header(shown, project, cx));
        page = match self.panel {
            Panel::Reader => {
                return page
                    .child(self.reader_panel(project, cx))
                    .into_any_element();
            }
            Panel::Agents => {
                let team = self.shell.upgrade().map(|s| s.read(cx).team_view.clone());
                return page.child(caption("project-team-help","Choose a helper or a group to answer in this project chat. New helpers join your team across Sovra.",cx)).children(team).into_any_element();
            }
            Panel::Saved => {
                return page
                    .child(self.library_panel(shown, project, cx))
                    .into_any_element();
            }
            Panel::Add => page.child(Self::add_panel(cx)),
            Panel::Note => page.child(self.note_panel(cx)),
            Panel::Board => return page.child(self.board_panel(project, cx)).into_any_element(),
            Panel::Meetings => {
                return page
                    .child(self.meetings_panel(project, cx))
                    .into_any_element();
            }
            Panel::Record => {
                return page
                    .children(
                        shown.recording_notice.as_ref().map(|message| {
                            caption("project-recording-notice", message.clone(), cx)
                        }),
                    )
                    .child(self.recording_panel(project, cx))
                    .into_any_element();
            }
            Panel::Coding => page.child(self.code_panel(project, cx)),
            Panel::Chats => page.child(self.chats_panel(shown, project, cx)),
            Panel::Sources | Panel::Conversations => {
                let rows = if self.panel == Panel::Sources {
                    if project.sources.is_empty() {
                        Self::add_panel(cx)
                    } else {
                        self.sources(shown, project, cx)
                    }
                } else if chats.is_empty() {
                    caption(
                        "project-no-chats",
                        "Send a message in this project to start its first chat.",
                        cx,
                    )
                } else {
                    self.chat_rows(chats, cx)
                };
                return page
                    .child(rows)
                    .child(
                        h_flex().child(design::button("project-list-done", "Done", cx).on_click(
                            cx.listener(|view, _, _, cx| view.toggle(Panel::Closed, cx)),
                        )),
                    )
                    .into_any_element();
            }
            Panel::About => page.child(self.about_panel(cx)),
            Panel::Share => page.child(self.share_panel(shown, project, cx)),
            Panel::Closed | Panel::Name => page,
        };
        if self.panel == Panel::Closed {
            if let Some((group, offer)) = shown
                .offers
                .iter()
                .find(|(_, offer)| offer.joined.as_ref() == Some(&project.id) && offer.newer)
            {
                let offer = offer.clone();
                let newer_text = format!("{} shared a newer version in {}.", offer.by, group);
                page = page.child(
                    h_flex()
                        .id("project-newer")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .p(t.space.medium)
                        .sovra_surface(Surface::Subtle, cx)
                        .child(
                            div()
                                .id("project-newer-text")
                                .test_support()
                                .role(Role::Note)
                                .aria_label(newer_text.clone())
                                .flex_1()
                                .min_w(t.layout.card_min_width)
                                .child(design::paragraph(newer_text)),
                        )
                        .child(
                            design::button("project-get-newer", "Get it", cx)
                                .small()
                                .on_click(cx.listener(move |view, _, _, cx| view.join(&offer, cx))),
                        ),
                );
            }
            if !project.about.is_empty() && self.panel != Panel::About {
                page = page.child(caption(
                    "project-about-shown",
                    format!("Every chat here knows: {}", project.about),
                    cx,
                ));
            }
            if nothing && project.board.cards.is_empty() && self.panel == Panel::Closed {
                page = page.child(caption(
                    "project-empty",
                    "Drag files or folders here, or use Add to choose them.",
                    cx,
                ));
            }
            if !project.code_projects.is_empty() {
                page = page.child(Self::linked_code(project, cx));
            }
            if !chats.is_empty() {
                page = page.child(self.chat_rows(chats, cx));
            }
            if !project.sources.is_empty() {
                page = page.child(self.sources(shown, project, cx));
            }
        }
        if self.panel == Panel::Closed
            && (!shown.saved.is_empty() || shown.last_recording.is_some())
        {
            page = page.child(self.recent_artifacts(shown, project, cx));
        }
        page.into_any_element()
    }
}

impl Render for ProjectsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let (exists, failed) = {
            let projects = &shell.read(cx).state.projects;
            (
                self.creating
                    .as_ref()
                    .is_some_and(|id| projects.book.get(id).is_some()),
                projects.notice.is_some(),
            )
        };
        if exists {
            let created = self.creating.take().filter(|_| self.meetings.picking);
            self.settle(cx);
            if let Some(id) = created {
                self.meetings_now(&id, cx);
            }
            self.name
                .update(cx, |state, cx| state.set_value("", window, cx));
        } else if failed {
            // The typed name is still there to try again.
            self.creating = None;
        }
        let (open, note_kept) = {
            let projects = &shell.read(cx).state.projects;
            let answered = self.saving_note.as_ref().and_then(|(id, before)| {
                projects
                    .note_answer
                    .as_ref()
                    .filter(|(project, _)| projects.note_answers > *before && project == id)
                    .map(|(_, kept)| *kept)
            });
            (
                projects.opened().map(|project| project.id.clone()),
                answered,
            )
        };
        self.library.scope(open.as_deref(), window, cx);
        if open != self.seen {
            self.find_chat
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.reader.clear();
            let composing = open.is_some()
                && self.filing.is_none()
                && gpui_kit::Focusable::focus_handle(shell.read(cx).composer_input.read(cx), cx)
                    .is_focused(window);
            self.seen = open;
            self.board.archived = false;
            self.recording_source = RecordingSource::Microphone;
            self.panel = Panel::Closed;
            self.more = false;
            self.moved.clear();
            if !composing {
                self.focus = PageFocus::Wanted;
            }
        }
        // A panel that closes takes the pressed control with it, and so does a
        // row that is removed. The keyboard keeps a place to go on from.
        let closed = self.panel == Panel::Closed && self.panel_shown != Panel::Closed;
        if self.panel_shown != self.panel {
            self.scroll.set_offset(gpui_kit::Point::default());
        }
        self.panel_shown = self.panel;
        if closed || window.focused(cx).is_none() {
            self.focus = PageFocus::Wanted;
        }
        if std::mem::replace(&mut self.focus, PageFocus::Kept) == PageFocus::Wanted {
            // The list's name box keeps focus when the person was sent to it,
            // which filing a chat does even while a project is open.
            let naming = (self.seen.is_none() || self.filing.is_some())
                && gpui_kit::Focusable::focus_handle(self.name.read(cx), cx).is_focused(window);
            if !naming && !window.has_active_dialog(cx) {
                self.page_focus.focus(window, cx);
            }
        }
        if let Some(kept) = note_kept {
            let id = self.saving_note.take().map(|(id, _)| id);
            if kept {
                self.note_for = None;
                self.note
                    .update(cx, |state, cx| state.set_value("", window, cx));
            } else if id == self.seen {
                // The words are still there to try again.
                self.panel = Panel::Note;
            }
        }
        let notice = shell
            .read(cx)
            .state
            .projects
            .notice
            .clone()
            .filter(|_| shell.read(cx).project_drop.is_none());
        let shown = Shown::of(shell.read(cx), self.panel, self.filing.is_some(), cx);
        let project = shown.opened.as_ref().filter(|_| self.filing.is_none());

        self.board
            .sync(project, shell.read(cx).state.projects.failed_updates);
        let body = match project {
            Some(project) => self.detail(&shown, project, cx),
            None => self.list(&shown, cx),
        };
        let accepts = project.is_some();
        // The keyboard lands here after a page change. A name lets a screen
        // reader say where the person now is.
        let place = project.map_or_else(
            || "Projects".to_owned(),
            |project| format!("The project {}", project.name),
        );
        let highlight = cx.theme().accent;
        v_flex()
            .id("projects-page")
            .test_support()
            .role(Role::ScrollView)
            .aria_label(place)
            .when(project.is_none(), |page| page.track_focus(&self.page_focus))
            .tab_stop(false)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(if accepts {
                t.space.medium
            } else {
                t.space.large
            })
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && view.close_open_panel(cx) {
                    cx.stop_propagation();
                }
            }))
            .when(accepts, |page| {
                page.drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(highlight))
                    .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| {
                        view.add_paths(paths.paths().to_vec(), cx);
                    }))
            })
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .max_w(if self.panel == Panel::Board {
                        t.layout.page_width
                    } else {
                        t.layout.reading_width
                    })
                    .mx_auto()
                    .gap(t.space.medium)
                    .children(notice.map(|message| {
                        design::announced(
                            h_flex()
                                .id("projects-notice")
                                .test_support()
                                .role(Role::Alert)
                                .aria_label(message.clone()),
                        )
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap(t.space.small)
                        .p(t.space.medium)
                        .sovra_surface(Surface::Subtle, cx)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .child(design::paragraph(message)),
                        )
                        .child(
                            design::button("projects-notice-close", "OK", cx)
                                .small()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    if let Some(shell) = view.shell.upgrade() {
                                        shell.update(cx, |shell, cx| {
                                            shell.state.projects.notice = None;
                                            shell.refresh(cx);
                                        });
                                    }
                                })),
                        )
                    }))
                    .child(body),
            )
            .into_any_element()
    }
}
