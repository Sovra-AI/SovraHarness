//! Projects: one named place for the chats, files and notes of one piece of work.
//!
//! Saved state is folded by the shell (`WorkspaceState::projects`); this view
//! keeps only what is being typed. A name is enough to start, one **Add**
//! button takes everything, and the page shows a few of each with the way to all.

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
use sovra_core::chat_group::FromGroup;
use sovra_core::file_index::IndexStatus;
use sovra_core::projects::SavedRecording;
use sovra_core::projects::{
    MAX_PROJECT_ABOUT, MAX_PROJECT_NAME, MAX_PROJECT_NOTE, OfferedProject, Project, ProjectCommand,
    ProjectEvent, ProjectSource, RecordingSource, SourceKind, offered_projects,
};
use sovra_core::{Command, Timestamp, format_relative_time};

use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, TextRole};
use crate::near_rows::{self, NearRows, row_key};
use crate::shell::{PendingDelete, Shell, wall_time};
use crate::widgets::record_fields::{input, textarea};

mod actions;
mod board;
pub(crate) mod chat;
mod code;
mod home;
mod library;
mod live;
mod meetings;
mod menus;
pub(crate) mod parts;
mod reader;
mod recording;
pub(crate) use recording::recording_banner;
mod sharing;

pub(crate) use meetings::MeetingFrom;
use menus::Menu;
use parts::{Line, State, Told, caption, section_title};

/// Chats offered under **Add**: the recent ones; older ones are one search away.
const OFFERED_CHATS: usize = 20;

/// A row that goes away when pressed lets the next one slide under the pointer.
/// The second press of a double-click must not land on that one.
const ROW_PAUSE: std::time::Duration = std::time::Duration::from_millis(500);

/// What is open in the place of the project's list; `Closed` is the list itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Closed,
    Agents,
    Reader,
    Saved,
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
    /// The menu open under its button in the bar.
    menu: Option<Menu>,
    menu_scroll: gpui_kit::ScrollHandle,
    panel: Panel,
    /// Where **Share** was pressed, and where going back from it leads.
    shared_from: Panel,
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
    add_focus: gpui_kit::FocusHandle,
    more_focus: gpui_kit::FocusHandle,
    /// The button of the card whose menu was opened last.
    card_focus: gpui_kit::FocusHandle,
    /// The button of the menu for a whole board.
    board_focus: gpui_kit::FocusHandle,
    /// The button of a menu that was put away. The keyboard goes on from there.
    menu_closed: Option<gpui_kit::FocusHandle>,
    /// The panel on the last frame, to notice one closing.
    panel_shown: Panel,
    /// A chat the person is putting into a project.
    filing: Option<String>,
    /// A project and the chat on its way into it. It opens there once it is in.
    following: Option<(String, String)>,
    show_deleted: bool,
    share: sharing::Draft,
    sharing: Option<sharing::Pending>,
    picker: Option<Task<()>>,
    /// The project the page last showed. A different one starts with nothing open.
    seen: Option<String>,
    /// The project that the search for a chat and the place on the page belong to.
    placed: Option<String>,
    /// The project whose note is being written, so it is not saved in another.
    note_for: Option<String>,
    /// Notes begun in other projects. Their words wait for the person there.
    notes: BTreeMap<String, String>,
    /// The project whose instructions are being changed, and what they were.
    about_for: Option<(String, String)>,
    /// Instructions begun in other projects and not saved: what they were, and
    /// the words that wait there.
    abouts: BTreeMap<String, (String, String)>,
    /// A note on its way to this project. Its words stay until it is kept.
    saving_note: Option<(String, u64)>,
    /// Chats moved in while the list is open. They keep their rows.
    moved: Vec<String>,
    row_pressed: Option<std::time::Instant>,
    /// Where the list was left, for coming back to it.
    home_scroll: gpui_kit::ScrollHandle,
    pub(crate) list_rows: NearRows,
    /// Where what is open in its place is.
    scroll: gpui_kit::ScrollHandle,
    _events: [Subscription; 3],
}

/// A chat by name, without its messages.
struct ChatRow {
    id: String,
    title: String,
    updated_at: Timestamp,
    in_project: bool,
    pinned: bool,
    current: bool,
    /// What it can hold of a group, looked up for the page that shares it.
    from: Vec<FromGroup>,
}

/// A project in the list, without what is in it.
struct ListedProject {
    id: String,
    name: String,
    /// How much is in it, in words.
    contents: String,
    updated_at: Timestamp,
}

struct SavedRow {
    id: String,
    title: String,
    kind: ArtifactKind,
    session_id: String,
    updated_at: Timestamp,
    from: Option<FromGroup>,
}

/// What one drawing of the page needs from the shared state.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each says one thing about what was read, and any of them may be true together"
)]
struct Shown {
    loaded: bool,
    opened: Option<Project>,
    active: Vec<ListedProject>,
    /// The id and the name of each.
    deleted: Vec<(String, String)>,
    /// Chats with something in them, newest first.
    chats: Vec<ChatRow>,
    /// Every chat of the open project is among them, so they can be counted.
    all_chats_here: bool,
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
                    from: if panel == Panel::Share {
                        state.from_groups_in(&thread.id)
                    } else {
                        Vec::new()
                    },
                })
                .collect();
            chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at));
            chats
        } else {
            Vec::new()
        };
        Self {
            loaded: state.projects.loaded,
            opened: opened.cloned(),
            active: if showing_list {
                let here: std::collections::HashSet<_> =
                    chats.iter().map(|chat| chat.id.as_str()).collect();
                book.active()
                    .into_iter()
                    .map(|project| {
                        let loaded = project
                            .chats
                            .iter()
                            .filter(|chat| here.contains(chat.as_str()))
                            .count();
                        ListedProject {
                            id: project.id.clone(),
                            name: project.name.clone(),
                            contents: project.whats_in(match loaded {
                                // Older chats are loaded when the project opens.
                                0 => project.chats.len(),
                                loaded => loaded,
                            }),
                            updated_at: project.updated_at,
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            },
            deleted: if showing_list {
                book.deleted()
                    .into_iter()
                    .map(|project| (project.id.clone(), project.name.clone()))
                    .collect()
            } else {
                Vec::new()
            },
            chats,
            all_chats_here: opened.is_some_and(|project| {
                project
                    .chats
                    .iter()
                    .all(|chat| state.threads.iter().any(|thread| thread.id == *chat))
            }),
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
                        updated_at: artifact.updated_at,
                        from: artifact.source.from_group(),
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
    /// What could not be read, each beginning with its place in the folder.
    issues: Vec<String>,
}

impl Reading {
    /// Whether something in `source` could not be read. The copies and notes of
    /// a project are in one folder: what is said about another one of them, or
    /// about the hidden place of what was removed, is not about this one.
    fn is_partial(&self, source: &ProjectSource, project: &Project) -> bool {
        if !self.partial || source.kind == SourceKind::Folder || self.issues.is_empty() {
            return self.partial;
        }
        let is_about = |issue: &str, other: &ProjectSource| {
            (other.path.file_name())
                .and_then(|name| issue.strip_prefix(&*name.to_string_lossy()))
                .is_some_and(|rest| rest.starts_with(": "))
        };
        self.issues.iter().any(|issue| {
            is_about(issue, source)
                || !(issue.starts_with('.')
                    || project
                        .sources
                        .iter()
                        .any(|other| other.kind != SourceKind::Folder && is_about(issue, other)))
        })
    }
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
                    issues: root.issues.clone(),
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
                issues: Vec::new(),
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

/// How far Sovra is with one thing a project can read.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a source can be busy, missing and worth another try in any mix"
)]
struct SourceState {
    words: &'static str,
    /// It has been read, and there is nothing to say about it.
    ready: bool,
    busy: bool,
    /// Reading stopped and can be tried again.
    retry: bool,
    /// The project's own copy is gone.
    missing: bool,
}

impl SourceState {
    fn of(source: &ProjectSource, project: &Project, reading: &BTreeMap<PathBuf, Reading>) -> Self {
        let root = source.index_path(project);
        let read = root.and_then(|path| reading.get(path));
        let status = read.map(|info| info.status);
        let paused = read.is_some_and(|info| info.paused);
        let partial = read.is_some_and(|info| info.is_partial(source, project));
        let missing = source.on && root.is_none();
        Self {
            words: if missing {
                "Copy missing"
            } else if source.on && paused {
                "Paused"
            } else if source.on && partial {
                "Scanned · partial"
            } else {
                source.reading_state(status)
            },
            ready: source.on && !paused && !partial && status == Some(IndexStatus::Ready),
            busy: !paused && matches!(status, Some(IndexStatus::Scanning | IndexStatus::Pending)),
            retry: source.on
                && matches!(
                    status,
                    Some(IndexStatus::Cancelled | IndexStatus::Interrupted | IndexStatus::Failed)
                ),
            missing,
        }
    }

    /// The person has to do something before this can be used.
    fn failed(self) -> bool {
        self.missing || self.retry
    }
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
        0 => "Files and notes are off".to_owned(),
        1 => "Uses 1 file or note".to_owned(),
        count => format!("Uses {count} files and notes"),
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

/// What Sovra has to say about the project, with the press that puts it away.
/// It stands over the list, or under the bar while the list is out of sight.
pub(crate) fn notice_line(
    message: String,
    close: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    design::announced(
        h_flex()
            .id("projects-notice")
            .test_support()
            .role(Role::Alert)
            .aria_label(message.clone()),
    )
    .w_full()
    .min_w_0()
    .items_center()
    .gap(t.space.small)
    .px(t.space.medium)
    .py(t.space.small)
    .rounded(t.radius.card)
    .bg(t.board.accent_soft)
    .child(
        div()
            .flex_1()
            .min_w_0()
            .whitespace_normal()
            .child(design::paragraph(message)),
    )
    .child(design::in_sight(
        design::text_button("projects-notice-close", "OK", cx)
            .flex_shrink_0()
            .on_click(close),
    ))
    .into_any_element()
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
            menu: None,
            menu_scroll: gpui_kit::ScrollHandle::new(),
            panel: Panel::Closed,
            shared_from: Panel::Closed,
            board: board::BoardState::default(),
            reader: reader::Reader::default(),
            meetings: meetings::MeetingsState::default(),
            recording_source: RecordingSource::Microphone,
            creating: None,
            page_focus: cx.focus_handle(),
            focus: PageFocus::Kept,
            add_focus: cx.focus_handle(),
            more_focus: cx.focus_handle(),
            card_focus: cx.focus_handle(),
            board_focus: cx.focus_handle(),
            menu_closed: None,
            panel_shown: Panel::Closed,
            filing: None,
            following: None,
            show_deleted: false,
            share: sharing::Draft::default(),
            sharing: None,
            picker: None,
            seen: None,
            placed: None,
            note_for: None,
            notes: BTreeMap::new(),
            about_for: None,
            abouts: BTreeMap::new(),
            saving_note: None,
            moved: Vec::new(),
            row_pressed: None,
            home_scroll: gpui_kit::ScrollHandle::new(),
            list_rows: NearRows::default(),
            scroll: gpui_kit::ScrollHandle::new(),
            _events: events,
        }
    }

    pub(crate) fn filing_chat(&self) -> bool {
        self.filing.is_some()
    }

    /// Whether what is open needs more of the page than a list does.
    pub(crate) fn wants_room(&self) -> bool {
        matches!(self.panel, Panel::Board | Panel::Reader)
    }

    /// Opens `panel` in the place of the list, or goes back to the list.
    fn go(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.menu = None;
        self.moved.clear();
        if panel != Panel::Reader {
            self.reader.clear();
        }
        // What was only opened to be read is not a draft, and is in nobody's way.
        if panel != Panel::Board {
            self.board.drop_unchanged(cx);
        }
        if panel != Panel::Meetings {
            self.meetings.drop_unchanged(cx);
        }
        if (panel, self.panel) != (Panel::Closed, Panel::Closed) {
            self.board.forget_ticks();
        }
        self.panel = panel;
        // These put the cursor in their own box.
        if !matches!(
            panel,
            Panel::Closed | Panel::Name | Panel::About | Panel::Note
        ) {
            self.focus = PageFocus::Wanted;
        }
        cx.notify();
    }

    pub(crate) fn sources_now(&mut self, cx: &mut Context<Self>) {
        self.go(Panel::Sources, cx);
    }

    pub(crate) fn agents_now(&mut self, cx: &mut Context<Self>) {
        self.go(Panel::Agents, cx);
    }

    /// The next frame shows `id` with something open already, so it does not
    /// start that project over.
    fn arrive(&mut self, id: &str) {
        if self.seen.as_deref() != Some(id) {
            self.recording_source = RecordingSource::Microphone;
        }
        self.seen = Some(id.to_owned());
    }

    /// Back to a quiet page with nothing open.
    pub(crate) fn settle(&mut self, cx: &mut Context<Self>) {
        self.go(Panel::Closed, cx);
        self.board.forget_ticks();
        self.filing = None;
        self.meetings.picking = false;
        self.focus = PageFocus::Wanted;
        self.scroll.set_offset(gpui_kit::Point::default());
    }

    pub(crate) fn board_now(&mut self, id: &str, cx: &mut Context<Self>) {
        self.arrive(id);
        self.board.archived = false;
        self.go(Panel::Board, cx);
    }

    /// The project's page with the menu of what can be added open.
    pub(crate) fn add_now(&mut self, id: &str, cx: &mut Context<Self>) {
        self.arrive(id);
        self.go(Panel::Closed, cx);
        self.menu = Some(Menu::Add);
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

    /// The chat stays where it was, and so does the person.
    fn stop_filing(&mut self, cx: &mut Context<Self>) {
        let chat = self.filing.take();
        self.settle(cx);
        if let Some(chat) = chat {
            self.show_chat(chat, cx);
        }
    }

    /// Opens a chat after what is going on now: the shell may be in the middle of it.
    fn show_chat(&self, chat: String, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.select_thread(&chat, cx));
        });
    }

    /// The chat that was put in a project is what the person sees there.
    pub(crate) fn follow_chat(&mut self, event: &ProjectEvent, cx: &mut Context<Self>) {
        let ProjectEvent::Changed(project) = event else {
            return;
        };
        let Some((id, chat)) = self
            .following
            .take_if(|(id, chat)| *id == project.id && project.chats.contains(chat))
        else {
            return;
        };
        // The shell is telling this, so it is not to be read before it has finished.
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                let there = shell.state.projects.opened().is_some_and(|p| p.id == id);
                if there && shell.state.active_tab == sovra_core::NavTab::Projects {
                    shell.select_thread(&chat, cx);
                }
            });
        });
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
        self.go(Panel::Name, cx);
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
        self.go(Panel::Closed, cx);
    }

    fn say(&self, message: String, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.upgrade() {
            shell.update(cx, |shell, cx| {
                shell.state.projects.notice = Some(message);
                shell.refresh(cx);
            });
        }
    }

    /// Puts the message away once what it speaks of was tried again, or dropped.
    fn quiet(&self, cx: &mut Context<Self>) {
        self.unsay(None, cx);
    }

    /// Puts `message` away if it is still what is said, or whatever is said.
    /// After what is going on now: Escape comes here from the middle of the shell.
    fn unsay(&self, message: Option<String>, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                let said = &mut shell.state.projects.notice;
                if said.is_some() && (message.is_none() || *said == message) {
                    *said = None;
                    shell.refresh(cx);
                }
            });
        });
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

    /// Opens the note box. Words written for another project do not follow, and
    /// are there again when the person writes a note in that one.
    fn write_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id(cx) else { return };
        if self.note_for.as_ref() != Some(&id) {
            let words = self.note.read(cx).value().to_string();
            if let Some(other) = self.note_for.take()
                && !words.trim().is_empty()
            {
                self.notes.insert(other, words);
            }
            let words = self.notes.remove(&id).unwrap_or_default();
            self.note.update(cx, |note, cx| {
                let end = words.len();
                note.set_value(words, window, cx);
                note.set_selected_range(end..end, cx);
            });
            self.note_for = Some(id);
        }
        self.note.update(cx, |note, cx| note.focus(window, cx));
        self.go(Panel::Note, cx);
    }

    /// What the note begun in `project` is called, for the way back to it.
    fn note_draft(&self, project: &str, cx: &App) -> Option<String> {
        if self
            .saving_note
            .as_ref()
            .is_some_and(|(id, _)| id == project)
        {
            return None;
        }
        let words = if self.note_for.as_deref() == Some(project) {
            self.note.read(cx).value().to_string()
        } else {
            self.notes.get(project)?.clone()
        };
        (!words.trim().is_empty()).then(|| note_title(&words))
    }

    fn drop_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_for = None;
        self.note
            .update(cx, |note, cx| note.set_value("", window, cx));
    }

    /// Opens the instructions. What was being typed is kept, for this project
    /// and for another one.
    fn write_about(&mut self, about: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id(cx) else { return };
        let writing = (self.about_for.as_ref()).is_some_and(|(open, _)| *open == id)
            && self.about_changed(cx);
        if !writing {
            let words = self.about.read(cx).value().to_string();
            if let Some((other, was)) = self.about_for.take()
                && other != id
                && words != was
            {
                self.abouts.insert(other, (was, words));
            }
            let (was, words) = self
                .abouts
                .remove(&id)
                .unwrap_or_else(|| (about.clone(), about));
            self.about.update(cx, |state, cx| {
                // The cursor goes after the words, as `fill` does for a one-line box.
                let end = words.len();
                state.set_value(words, window, cx);
                state.set_selected_range(end..end, cx);
            });
            self.about_for = Some((id, was));
        }
        self.about.update(cx, |state, cx| state.focus(window, cx));
        self.go(Panel::About, cx);
    }

    /// Whether the instructions in the box are not what they were.
    fn about_changed(&self, cx: &App) -> bool {
        (self.about_for.as_ref())
            .is_some_and(|(_, was)| self.about.read(cx).value().as_ref() != was)
    }

    /// Whether instructions were begun for `project` and not saved.
    fn about_unsaved(&self, project: &str, cx: &App) -> bool {
        if (self.about_for.as_ref()).is_some_and(|(open, _)| open == project) {
            self.about_changed(cx)
        } else {
            self.abouts.contains_key(project)
        }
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
        self.go(Panel::Closed, cx);
    }

    fn open_id(&self, cx: &App) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        shell.state.projects.opened().map(|p| p.id.clone())
    }

    /// Escape and Back: first the menu, then what is open in the list's place,
    /// one step at a time as its arrow does. What was typed stays for the next
    /// time it opens.
    pub(crate) fn close_open_panel(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(menu) = self.menu.take() {
            self.menu_closed = Some(self.focus_of(menu));
            cx.notify();
            return true;
        }
        if self.filing.is_some() {
            self.stop_filing(cx);
            return true;
        }
        if self.panel == Panel::Closed {
            return false;
        }
        self.step_back(cx);
        true
    }

    fn step_back(&mut self, cx: &mut Context<Self>) {
        self.leave_task(cx);
        if self.panel == Panel::Board
            && let Some(from_page) = self.board.close_form(self.seen.as_deref())
        {
            self.focus = PageFocus::Wanted;
            self.quiet(cx);
            if from_page {
                self.go(Panel::Closed, cx);
            }
            cx.notify();
            return;
        }
        if self.panel == Panel::Meetings && self.meetings.leads_to_list(self.seen.as_deref()) {
            self.list_meetings(cx);
            return;
        }
        if self.panel == Panel::Meetings && self.meetings.leads_to_artifacts(self.seen.as_deref()) {
            self.go(Panel::Saved, cx);
            return;
        }
        let to = match self.panel {
            Panel::Reader => self.reader.back(),
            Panel::Share => std::mem::replace(&mut self.shared_from, Panel::Closed),
            _ => Panel::Closed,
        };
        self.go(to, cx);
    }

    /// Escape in the box for a chat's name ends only that.
    fn stop_renaming_chat(&self, cx: &mut Context<Self>) -> bool {
        self.panel == Panel::Conversations
            && self.menu.is_none()
            && self
                .shell
                .update(cx, |shell, cx| {
                    let renaming = shell.state.renaming_thread_id.is_some();
                    if renaming {
                        shell.cancel_rename_thread(cx);
                    }
                    renaming
                })
                .unwrap_or_default()
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let (Some(shell), Some(id)) = (self.shell.upgrade(), self.open_id(cx)) {
            shell.update(cx, |shell, cx| shell.add_to_project(&id, paths, cx));
            self.go(Panel::Closed, cx);
        }
    }

    fn zone(&self, cx: &App) -> sovra_core::LocalZone {
        self.shell
            .upgrade()
            .map_or_else(sovra_core::LocalZone::utc, |shell| {
                shell.read(cx).state.local_zone_or_utc()
            })
    }

    /// The time on the person's own clock.
    fn clock(&self, cx: &App) -> sovra_core::LocalTime {
        self.zone(cx).local(wall_time())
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
                        view.go(Panel::Closed, cx);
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
        self.go(Panel::Closed, cx);
    }

    /// What scrolls the page now. The list keeps its place while something else is open.
    fn page_scroll(&self) -> &gpui_kit::ScrollHandle {
        if self.panel == Panel::Closed {
            &self.home_scroll
        } else {
            &self.scroll
        }
    }

    /// The page for a long list on it, of which the row `stays` has something open.
    fn page(&self, stays: Option<u64>, cx: &App) -> near_rows::Page<'_> {
        near_rows::Page {
            scroll: self.page_scroll(),
            read_aloud: (self.shell.upgrade()).is_some_and(|shell| shell.read(cx).read_aloud),
            stays,
        }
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
                    .child(h_flex().child(design::in_sight(
                        design::calm_button("project-filing-cancel", "Cancel", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.stop_filing(cx))),
                    ))),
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
                .child(parts::field(
                    "What are you working on?",
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            div().prefer_width(t.layout.card_min_width).child(
                                Input::new(&self.name)
                                    .id("project-name-input")
                                    .aria_label("Project name"),
                            ),
                        )
                        .child(design::in_sight(design::resting(
                            design::action_button("project-create", "Create project", cx)
                                .on_click(cx.listener(|view, _, _, cx| view.create(cx))),
                            !typed || self.creating.is_some(),
                            cx,
                        ))),
                    cx,
                )),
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
        let keys: Vec<_> = projects
            .iter()
            .map(|project| row_key(&project.id))
            .collect();
        let moving = filing.is_some();
        let rows = self
            .list_rows
            .list(&keys, self.page(None, cx), cx, |index| {
                self.project_row(index, &projects[index], moving, now, cx)
            });
        page = page.child(rows.gap(t.space.hair).id("projects-list").test_support());
        let offered: Vec<_> = shown
            .offers
            .iter()
            .filter(|(_, offer)| offer.joined.is_none())
            .collect();
        if !offered.is_empty() && filing.is_none() {
            // Exclusive Group Inbox: unaccepted shared projects stay in Groups -> Shared
            // until explicitly joined. Show a subtle pointer here instead.
            let count = offered.len();
            page = page.child(
                h_flex()
                    .id("projects-group-hint")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .px(t.space.small)
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(t.text_secondary)
                            .child(design::paragraph(if count == 1 {
                                "1 shared project is waiting in Groups.".to_owned()
                            } else {
                                format!("{count} shared projects are waiting in Groups.")
                            })),
                    )
                    .child(design::in_sight(
                        design::text_button("projects-open-groups", "Open Groups", cx).on_click(
                            cx.listener(|view, _, _, cx| {
                                let _ = view.shell.update(cx, |shell, cx| {
                                    shell.select_tab(sovra_core::NavTab::Groups, cx);
                                });
                            }),
                        ),
                    )),
            );
        }
        if !deleted.is_empty() && filing.is_none() {
            page = page.child(
                h_flex().px(t.space.small).child(design::in_sight(
                    design::quiet_button(
                        "projects-deleted",
                        None,
                        format!("Recently deleted ({})", deleted.len()),
                        Some(if self.show_deleted {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        }),
                        cx,
                    )
                    .toggled(self.show_deleted)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.show_deleted = !view.show_deleted;
                        cx.notify();
                    })),
                )),
            );
            if self.show_deleted {
                page = page.child(v_flex().w_full().gap(t.space.compact).children(
                    deleted.iter().enumerate().map(|(index, (id, name))| {
                        let id = id.clone();
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(t.space.small)
                            .px(t.space.small)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Body, cx)
                                    .text_color(t.text_secondary)
                                    .child(name.clone()),
                            )
                            .child(design::in_sight(
                                design::text_button(("project-restore", index), "Restore", cx)
                                    .flex_shrink_0()
                                    .accessibility_label(format!("Restore {name}"))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if view.row_press() {
                                            send(ProjectCommand::Restore { id: id.clone() }, cx);
                                        }
                                    })),
                            ))
                    }),
                ));
            }
        }
        page.into_any_element()
    }

    /// One project in the list. `moving`: a chat is on its way into the one that is chosen.
    fn project_row(
        &self,
        index: usize,
        project: &ListedProject,
        moving: bool,
        now: Timestamp,
        cx: &Context<Self>,
    ) -> AnyElement {
        #[cfg(test)]
        crate::page_costs::built("project");
        let id = project.id.clone();
        let details = format!(
            "{} · {}",
            project.contents,
            format_relative_time(project.updated_at, now)
        );
        let open = parts::line(
            ("project-card", index),
            if moving {
                format!("Move the chat to {}", project.name)
            } else if self.meetings.picking {
                format!("Open meetings for {}", project.name)
            } else {
                format!("Open the project {}", project.name)
            },
            Line {
                icon: IconName::Folder,
                state: State::Fine,
                name: project.name.clone().into(),
                detail: details.clone().into(),
                told: Some(Told {
                    id: ("project-card-details", index).into(),
                    role: Role::Note,
                    words: details.into(),
                }),
            },
            false,
            cx,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            let moving = view.filing.take();
            if let Some(shell) = view.shell.upgrade() {
                if let Some(session_id) = moving {
                    view.following = Some((id.clone(), session_id.clone()));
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
        }));
        parts::row(cx)
            .child(design::in_sight(open))
            .into_any_element()
    }

    /// The way back to the list, at the top of everything that opens in its place.
    fn back(cx: &Context<Self>) -> gpui_kit::component::button::Button {
        design::quiet_icon_button(
            "project-overview",
            IconName::ChevronLeft,
            "Back to the project",
            cx,
        )
        .on_click(cx.listener(|view, _, _, cx| view.go(Panel::Closed, cx)))
    }

    fn rename_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let empty = self.rename.read(cx).value().trim().is_empty();
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-rename-title",
                "Rename project",
                Vec::new(),
                cx,
            ))
            .child(parts::field(
                "Name",
                Input::new(&self.rename)
                    .id("project-rename-input")
                    .aria_label("Project name"),
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(design::resting(
                        design::action_button("project-rename-save", "Save", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.save_name(cx))),
                        empty,
                        cx,
                    )))
                    .child(design::in_sight(
                        design::calm_button("project-rename-cancel", "Cancel", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.go(Panel::Closed, cx))),
                    )),
            )
            .into_any_element()
    }

    fn note_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("project-note-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-note-title",
                "New note",
                Vec::new(),
                cx,
            ))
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
                    .child(design::in_sight(
                        design::action_button("project-note-save", "Save note", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.save_note(cx))),
                    ))
                    .child(design::in_sight(
                        design::calm_button("project-note-cancel", "Cancel", cx).on_click(
                            cx.listener(|view, _, window, cx| {
                                view.drop_note(window, cx);
                                view.go(Panel::Closed, cx);
                            }),
                        ),
                    )),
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
        let now = wall_time();
        v_flex()
            .id("project-chats-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-chats-panel-title",
                "Add a chat you already had",
                Vec::new(),
                cx,
            ))
            .child(caption(
                "project-chats-help",
                if none {
                    "There are no other chats to add."
                } else {
                    "Choose a chat to move here. Only this project's chats can use what was said in it. For an older chat, open it and press Put in a project."
                },
                cx,
            ))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.hair)
                    .children(offered.into_iter().enumerate().map(|(index, thread)| {
                        let (id, session_id) = (project.id.clone(), thread.id.clone());
                        // Ticked once it really is here; a refused move can be tried again.
                        let moved = thread.in_project && self.moved.contains(&thread.id);
                        parts::row(cx).child(design::in_sight(
                            parts::line(
                                ("project-offer-chat", index),
                                if moved {
                                    format!("Moved {} here", thread.title)
                                } else {
                                    format!("Move {} here", thread.title)
                                },
                                Line {
                                    icon: if moved { IconName::Check } else { IconName::Plus },
                                    state: State::Fine,
                                    name: thread.title.clone().into(),
                                    detail: if moved {
                                        "In this project now".into()
                                    } else {
                                        format_relative_time(thread.updated_at, now).into()
                                    },
                                    told: None,
                                },
                                false,
                                cx,
                            )
                            .disabled(moved)
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.moved.push(session_id.clone());
                                    send(
                                        ProjectCommand::AddChat {
                                            id: id.clone(),
                                            session_id: session_id.clone(),
                                        },
                                        cx,
                                    );
                                    cx.notify();
                                },
                            )),
                        ))
                    })),
            )
            .child(h_flex().child(design::in_sight(
                design::calm_button("project-chats-done", "Done", cx)
                    .on_click(cx.listener(|view, _, _, cx| view.go(Panel::Closed, cx))),
            )))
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
            let Some((from, text)) = (shell.groups(cx).project_groups.iter())
                .flat_map(|group| (group.projects.iter()).map(|item| (group.audience.id, item)))
                .find(|(_, item)| item.id == shared && item.is_latest())
                .map(|(group, item)| ((group, item.space), item.content.to_string()))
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
                    from,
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
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-about-title",
                "Instructions",
                Vec::new(),
                cx,
            ))
            .child(caption(
                "project-about-help",
                "Anything every chat here should know. For example: “The budget is 8,000 and the builder is called Sam.”",
                cx,
            ))
            .child(
                div()
                    .id("project-about-text")
                    .test_support()
                    .w_full()
                    .child(Textarea::new(&self.about).aria_label("Instructions for this project")),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(
                        design::action_button("project-about-save", "Save", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.save_about(cx))),
                    ))
                    .child(design::in_sight(
                        design::calm_button("project-about-cancel", "Cancel", cx).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.about_for = None;
                                view.go(Panel::Closed, cx);
                            }),
                        ),
                    )),
            )
            .into_any_element()
    }

    /// Everything the project can read, each with its switch.
    fn sources(shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let add = |id, icon, words: &'static str, cx: &Context<Self>| {
            design::calm_button(id, words, cx).icon(icon)
        };
        let rows: Vec<_> = project
            .sources
            .iter()
            .enumerate()
            .map(|(index, source)| Self::source_row(shown, project, source, index, cx))
            .collect();
        v_flex()
            .id("project-sources")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-sources-title",
                "Files and notes",
                Vec::new(),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(
                        add("project-sources-files", IconName::FileText, "Files", cx).on_click(
                            cx.listener(|view, _, window, cx| view.choose(false, window, cx)),
                        ),
                    ))
                    .child(design::in_sight(
                        add("project-sources-folder", IconName::Folder, "Folder", cx).on_click(
                            cx.listener(|view, _, window, cx| view.choose(true, window, cx)),
                        ),
                    ))
                    .child(design::in_sight(
                        add("project-sources-note", IconName::StickyNote, "Note", cx).on_click(
                            cx.listener(|view, _, window, cx| view.write_note(window, cx)),
                        ),
                    )),
            )
            .child(caption(
                "project-sources-help",
                if rows.is_empty() {
                    "Nothing here yet. Files are copied into the project. A folder stays where it is, and Sovra keeps up with changes in it."
                } else {
                    "Chats in this project use what is switched on."
                },
                cx,
            ))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.hair)
                    .children(rows),
            )
            .into_any_element()
    }

    /// One thing a project can read: what opens it, how far reading is, its
    /// switch, and the press that takes it out.
    fn source_row(
        shown: &Shown,
        project: &Project,
        source: &ProjectSource,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let label = source.label();
        let state = SourceState::of(source, project, &shown.reading);
        let key = PendingDelete::project_thing(&project.id, &source.path);
        let armed = PendingDelete::is(cx, &key);
        let (id, path) = (project.id.clone(), source.path.clone());
        let (switch_id, switch_path, on) = (project.id.clone(), source.path.clone(), source.on);
        let remove = if armed {
            design::text_button(("project-source-remove", index), "Remove?", cx)
                .mx_0()
                .flex_shrink_0()
                .bg(t.board.failed_soft)
                .text_color(t.board.failed)
                .accessibility_label(format!("Click again to remove {label}"))
        } else {
            design::quiet_icon_button(
                ("project-source-remove", index),
                IconName::Close,
                format!("Remove {label}"),
                cx,
            )
        }
        .tooltip(if armed {
            "Click again to remove it"
        } else {
            match source.kind {
                SourceKind::Folder => {
                    "Take this out of the project. The folder itself is not touched."
                }
                SourceKind::File => {
                    "Take this copy out of the project. Your own file is not touched."
                }
                SourceKind::Note => "Take this note out of the project.",
            }
        })
        .on_click(cx.listener(move |view, _, _, cx| {
            let _ = view.shell.update(cx, |shell, cx| {
                shell.request_remove_project_thing(&id, &path, cx);
            });
            cx.notify();
        }));
        parts::row(cx)
            .id(("project-source", index))
            .test_support()
            .child(design::in_sight(
                Self::source_line(project, source, index, state, false, cx).when(!on, |line| {
                    // Its switch is at the end of this row.
                    line.disabled(true)
                        .accessibility_label(format!("{label} is off"))
                        .tooltip("Switch this item on to read it")
                }),
            ))
            .child(design::in_sight(Self::refresh_button(
                project, source, index, state, cx,
            )))
            .child(design::group_in_sight(
                div()
                    .id(("project-source-switch", index))
                    .flex_shrink_0()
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
                                        id: switch_id.clone(),
                                        path: switch_path.clone(),
                                        on: *on,
                                    },
                                    cx,
                                );
                            }),
                    ),
            ))
            .child(design::in_sight(remove))
            .into_any_element()
    }

    /// Reads one thing again: a word when reading failed, and an icon otherwise.
    fn refresh_button(
        project: &Project,
        source: &ProjectSource,
        index: usize,
        state: SourceState,
        cx: &Context<Self>,
    ) -> gpui_kit::component::button::Button {
        let label = source.label();
        let (id, path) = (project.id.clone(), source.path.clone());
        let words = if state.retry { "Try again" } else { "Refresh" };
        let button = if state.retry {
            design::text_button(("project-source-refresh", index), words, cx)
                .mx_0()
                .flex_shrink_0()
        } else {
            design::quiet_icon_button(
                ("project-source-refresh", index),
                IconName::RefreshCw,
                words,
                cx,
            )
        };
        button
            .accessibility_label(format!("{words} {label}"))
            .disabled(!source.on || state.busy || state.missing)
            .tooltip(if !source.on {
                "Switch this item on to refresh it"
            } else if state.missing {
                "This copy is missing. Add it again."
            } else if state.busy {
                "Sovra is already reading this"
            } else if source.kind == SourceKind::Folder {
                "Read this folder again"
            } else {
                "Read the project's copies and notes again"
            })
            .on_click(cx.listener(move |view, _, _, cx| {
                let _ = view.shell.update(cx, |shell, cx| {
                    shell.refresh_project_source(id.clone(), path.clone(), false, cx);
                });
            }))
    }

    /// Every chat of the project, with a search and what can be done with one.
    fn chats_page(&self, shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut chats = shown.chats_of(project);
        let none = chats.is_empty();
        chats.sort_by_key(|row| !row.pinned);
        let filter = self.find_chat.read(cx).value().trim().to_lowercase();
        chats.retain(|row| row.title.to_lowercase().contains(&filter));
        let rename = self.shell.upgrade().and_then(|shell| {
            let shell = shell.read(cx);
            Some((
                shell.state.renaming_thread_id.clone()?,
                shell.rename_thread_input.clone(),
            ))
        });
        let now = wall_time();
        let page = v_flex()
            .id("project-chats")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-chats-title",
                "Chats",
                vec![
                    design::in_sight(
                        design::calm_button("project-chats-new", "New chat", cx)
                            .icon(IconName::Plus)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.start_chat(window, cx);
                            })),
                    )
                    .into_any_element(),
                ],
                cx,
            ));
        if none {
            return page
                .child(caption(
                    "project-no-chats",
                    "Send a message in this project to start its first chat.",
                    cx,
                ))
                .into_any_element();
        }
        let no_match = chats.is_empty();
        let rows: Vec<_> = chats
            .into_iter()
            .enumerate()
            .map(
                |(index, chat)| match rename.as_ref().filter(|(id, _)| *id == chat.id) {
                    Some((_, input)) => Self::chat_rename(chat, input, cx),
                    None => Self::chat_row(index, chat, now, cx),
                },
            )
            .collect();
        page.child(
            Input::new(&self.find_chat)
                .id("project-find-chat")
                .aria_label("Search project chats"),
        )
        .when(no_match, |page| {
            page.child(caption(
                "project-no-match",
                "No chats match this search.",
                cx,
            ))
        })
        .child(v_flex().w_full().min_w_0().gap(t.space.hair).children(rows))
        .into_any_element()
    }

    fn chat_rename(
        chat: &ChatRow,
        input: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = chat.id.clone();
        let empty = input.read(cx).value().trim().is_empty();
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .px(t.space.small)
            .child(
                div().prefer_width(t.layout.card_min_width).child(
                    Input::new(input)
                        .id("project-rename-chat-input")
                        .aria_label("Chat title"),
                ),
            )
            .child(design::in_sight(design::resting(
                design::calm_button("project-rename-chat-save", "Save", cx).on_click(cx.listener(
                    move |view, _, _, cx| {
                        let _ = view
                            .shell
                            .update(cx, |shell, cx| shell.commit_rename_thread(&id, cx));
                    },
                )),
                empty,
                cx,
            )))
            .child(design::in_sight(
                design::button("project-rename-chat-cancel", "Cancel", cx)
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| {
                        let _ = view.shell.update(cx, Shell::cancel_rename_thread);
                    })),
            ))
            .into_any_element()
    }

    fn chat_row(
        index: usize,
        chat: &ChatRow,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (pin_id, rename_id, remove_id) = (chat.id.clone(), chat.id.clone(), chat.id.clone());
        let title = &chat.title;
        parts::row(cx)
            .child(Self::chat_line(index, chat, now, cx))
            .child(design::in_sight(
                design::quiet_icon_button(
                    ("project-chat-pin", index),
                    IconName::Pin,
                    format!("{} {title}", if chat.pinned { "Unpin" } else { "Pin" }),
                    cx,
                )
                .selected(chat.pinned)
                .tooltip(if chat.pinned { "Unpin" } else { "Pin to top" })
                .on_click(cx.listener(move |view, _, _, cx| {
                    let _ = view
                        .shell
                        .update(cx, |shell, cx| shell.toggle_thread_pin(&pin_id, cx));
                })),
            ))
            .child(design::in_sight(
                design::quiet_icon_button(
                    ("project-chat-rename", index),
                    IconName::Pencil,
                    format!("Rename {title}"),
                    cx,
                )
                .tooltip("Rename chat")
                .on_click(cx.listener(move |view, _, window, cx| {
                    let _ = view.shell.update(cx, |shell, cx| {
                        shell.begin_rename_thread(&rename_id, window, cx);
                    });
                })),
            ))
            .child(design::in_sight(
                design::quiet_icon_button(
                    ("project-chat-out", index),
                    IconName::Close,
                    format!("Take {title} out of this project"),
                    cx,
                )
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
            ))
            .into_any_element()
    }

    /// The team, to choose who answers in this project's chat.
    fn helpers_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let team = self.shell.upgrade().map(|s| s.read(cx).team_view.clone());
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-team-title",
                "Helpers",
                Vec::new(),
                cx,
            ))
            .child(caption(
                "project-team-help",
                "Choose a helper or a group to answer in this project chat. New helpers join your team across Sovra.",
                cx,
            ))
            .children(team)
            .into_any_element()
    }

    fn detail(&self, shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        match self.panel {
            Panel::Closed => self.home(shown, project, cx),
            Panel::Reader => self.reader_panel(project, cx),
            Panel::Agents => self.helpers_page(cx),
            Panel::Saved => self.library_panel(shown, project, cx),
            Panel::Note => self.note_panel(cx),
            Panel::Board => self.board_panel(project, cx),
            Panel::Meetings => self.meetings_panel(project, cx),
            Panel::Record => self.recording_panel(shown, project, cx),
            Panel::Coding => self.code_panel(project, cx),
            Panel::Chats => self.chats_panel(shown, project, cx),
            Panel::Conversations => self.chats_page(shown, project, cx),
            Panel::Sources => Self::sources(shown, project, cx),
            Panel::Name => self.rename_panel(cx),
            Panel::About => self.about_panel(cx),
            Panel::Share => self.share_panel(shown, project, cx),
        }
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
        // A typed command can open a part of another project at once. The words
        // of a search and the place on the page stay behind then, too.
        let place = open.clone().filter(|_| self.filing.is_none());
        if place != self.placed {
            self.placed = place;
            self.find_chat
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.home_scroll.set_offset(gpui_kit::Point::default());
        }
        if open != self.seen {
            self.reader.clear();
            let composing = open.is_some()
                && self.filing.is_none()
                && gpui_kit::Focusable::focus_handle(shell.read(cx).composer_input.read(cx), cx)
                    .is_focused(window);
            self.seen = open;
            self.board.archived = false;
            self.recording_source = RecordingSource::Microphone;
            self.go(Panel::Closed, cx);
            self.board.forget_ticks();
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
        let lost = window.focused(cx).is_none();
        if closed || lost {
            self.focus = PageFocus::Wanted;
        }
        // A menu gives the keyboard back to what had it. After a click that is
        // the page, where nothing shows how to open the menu again, or the button
        // of the menu before this one.
        let menus = [
            &self.add_focus,
            &self.more_focus,
            &self.card_focus,
            &self.board_focus,
        ];
        let on_a_menu = menus.iter().any(|button| button.is_focused(window));
        if let Some(button) = self.menu_closed.take()
            && !closed
            && (lost || on_a_menu || self.page_focus.is_focused(window))
        {
            self.focus = PageFocus::Kept;
            button.focus(window, cx);
        }
        if std::mem::replace(&mut self.focus, PageFocus::Kept) == PageFocus::Wanted {
            // The list's name box keeps focus when the person was sent to it,
            // which filing a chat does even while a project is open.
            let naming = (self.seen.is_none() || self.filing.is_some())
                && gpui_kit::Focusable::focus_handle(self.name.read(cx), cx).is_focused(window);
            // A menu that was opened by a chat phrase keeps the keyboard, too.
            if !naming && self.menu.is_none() && !window.has_active_dialog(cx) {
                self.page_focus.focus(window, cx);
            }
        }
        if let Some(kept) = note_kept {
            let id = self.saving_note.take().map(|(id, _)| id);
            if !kept {
                if id == self.seen {
                    // The words are still there to try again.
                    self.write_note(window, cx);
                }
            } else if id == self.note_for {
                self.drop_note(window, cx);
            } else if let Some(id) = id {
                // Another project's note is in the box by now.
                self.notes.remove(&id);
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
        let live = project.map_or_else(Vec::new, |project| {
            let groups = shell.read(cx).groups(cx).memberships.clone();
            self.live_part(project, &groups, cx)
        });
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
        let scroll = self.page_scroll();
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
            .p(if accepts {
                t.space.medium
            } else {
                t.space.large
            })
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && (view.stop_renaming_chat(cx) || view.close_open_panel(cx))
                {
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
                    .max_w(match self.panel {
                        // The list has two sides where there is room for them.
                        Panel::Closed if accepts => t.layout.page_width,
                        Panel::Board => t.layout.page_width,
                        _ => t.layout.reading_width,
                    })
                    .mx_auto()
                    .gap(t.space.medium)
                    .children(notice.map(|message| {
                        notice_line(
                            message,
                            cx.listener(|view, _: &gpui_kit::ClickEvent, _, cx| {
                                let _ = view.shell.update(cx, |shell, cx| {
                                    shell.state.projects.notice = None;
                                    shell.refresh(cx);
                                });
                            }),
                            cx,
                        )
                    }))
                    .children(live)
                    .child(body),
            )
            .map(|page| design::follows_keyboard(scroll, page))
            .into_any_element()
    }
}
