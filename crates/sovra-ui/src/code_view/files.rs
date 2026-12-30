//! The Files side of the Code workspace: the project's folders as a tree with git's
//! colours, a find-a-file box, read-only file tabs and the editor that shows them.
//! The listings and texts live in the shell's state; this only renders and asks.

use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Editor, EditorState, Input, InputEvent},
    v_flex,
};
use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Image, ImageFormat, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window, div, img, relative,
};
use sovra_core::code::{
    CodeCommand, CodeEntry, CodeSessionSummary, FileChange, FileState, FolderEntry, Found,
    FoundFiles, readout,
};

use super::{ChangesList, CodeView, Drawing, Front, TabBody, transcript::diff_rows};
use crate::design::{self, SovraStyled as _, Surface, TextRole};

/// Said where a file would be, before one is open.
const NOTHING_OPEN: &str = "Nothing open yet";

/// What the Files pane shows for one session, copied out of the shell's state without
/// the open files' text.
#[derive(Default)]
pub(super) struct FilesView {
    folders: BTreeMap<String, Found<FolderEntry>>,
    found: Option<FoundFiles>,
    error: Option<(String, String)>,
    active: Option<String>,
    /// git's state per changed path, for the tree's colours.
    states: BTreeMap<String, FileState>,
    /// The helper's latest change per file in this session, newest last.
    changes: Vec<FileChange>,
    /// The paths in `changes`, for the tree's per-row lookup.
    changed: std::collections::BTreeSet<String>,
}

/// The key under which a session's folder is remembered as expanded or requested.
pub(super) fn folder_key(session_id: &str, path: &str) -> String {
    format!("{session_id}\n{path}")
}

/// The editor's language for a file, from its name; unknown kinds stay plain.
pub(super) fn language_for(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    match name.as_str() {
        "dockerfile" => return "dockerfile".to_owned(),
        "makefile" | "justfile" => return "make".to_owned(),
        _ => {}
    }
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension {
        "rs" => "rust",
        "py" => "python",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "md" | "markdown" => "markdown",
        "yml" | "yaml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "c" | "h" => "c",
        "cc" | "cpp" | "hpp" => "cpp",
        "kt" => "kotlin",
        "rb" => "ruby",
        "svg" => "xml",
        "htm" => "html",
        other => other,
    }
    .to_owned()
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl CodeView {
    /// What the files pane shows, built once per Code event and shared by the
    /// tree and the editor (both ask on every frame).
    pub(super) fn files_view(&self, session_id: &str, cx: &App) -> std::rc::Rc<FilesView> {
        if let Some((cached_session, revision, view)) = &*self.files_cache.borrow()
            && cached_session == session_id
            && *revision == self.code_revision
        {
            return view.clone();
        }
        let view = std::rc::Rc::new(self.build_files_view(session_id, cx));
        *self.files_cache.borrow_mut() =
            Some((session_id.to_owned(), self.code_revision, view.clone()));
        view
    }

    fn build_files_view(&self, session_id: &str, cx: &App) -> FilesView {
        let Some(shell) = self.shell.upgrade() else {
            return FilesView::default();
        };
        let state = &shell.read(cx).state.code;
        let states: BTreeMap<String, FileState> = state
            .git
            .get(session_id)
            .and_then(|git| git.status.as_ref())
            .map(|status| {
                status
                    .files
                    .iter()
                    .map(|file| {
                        let state = if file.unstaged == FileState::Unchanged {
                            file.staged
                        } else {
                            file.unstaged
                        };
                        (file.path.clone(), state)
                    })
                    .collect()
            })
            .unwrap_or_default();
        // The latest change per path, newest last; one pass, one copy per file.
        let mut latest: Vec<Option<&FileChange>> = Vec::new();
        let mut slot_of: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for entry in state
            .transcripts
            .get(session_id)
            .map(|transcript| transcript.entries.as_slice())
            .unwrap_or_default()
        {
            if let CodeEntry::Call(call) = entry {
                for change in call.changes() {
                    if let Some(earlier) = slot_of.insert(change.path.as_str(), latest.len()) {
                        latest[earlier] = None;
                    }
                    latest.push(Some(change));
                }
            }
        }
        let changes: Vec<FileChange> = latest.into_iter().flatten().cloned().collect();
        let changed = changes.iter().map(|change| change.path.clone()).collect();
        match state.files.get(session_id) {
            Some(files) => FilesView {
                folders: files.folders.clone(),
                found: files.found.clone(),
                error: files.error.clone(),
                active: files.active.clone(),
                states,
                changes,
                changed,
            },
            None => FilesView {
                states,
                changes,
                changed,
                ..FilesView::default()
            },
        }
    }

    /// Asks for a folder's listing once; a later answer or failure shows in the pane.
    /// `listed` is whether the state already has it (the caller knows where the state
    /// is readable: the shell may be mid-update when an event arrives).
    pub(super) fn request_folder(&mut self, session_id: &str, path: &str, cx: &mut Context<Self>) {
        self.dispatch(
            CodeCommand::ListFolder {
                session_id: session_id.to_owned(),
                path: path.to_owned(),
            },
            cx,
        );
    }

    /// Lists the project folder and every folder already shown again: after a turn the
    /// helper may have added or removed files. `state` is passed in because the shell may
    /// be mid-update when the event arrives.
    pub(super) fn refresh_folders(
        &mut self,
        session_id: &str,
        state: &sovra_core::code::CodeState,
        cx: &mut Context<Self>,
    ) {
        let mut paths: Vec<String> = vec![String::new()];
        if let Some(files) = state.files.get(session_id) {
            paths.extend(
                files
                    .folders
                    .keys()
                    .filter(|path| !path.is_empty())
                    .cloned(),
            );
        }
        for path in paths {
            self.request_folder(session_id, &path, cx);
        }
    }

    fn file_clicked(
        &mut self,
        session_id: &str,
        path: &str,
        is_folder: bool,
        cx: &mut Context<Self>,
    ) {
        if is_folder {
            let key = folder_key(session_id, path);
            if !self.expanded_folders.remove(&key) {
                self.expanded_folders.insert(key);
                let listed = self.shell.upgrade().is_some_and(|shell| {
                    shell
                        .read(cx)
                        .state
                        .code
                        .files
                        .get(session_id)
                        .is_some_and(|files| files.folders.contains_key(path))
                });
                if !listed {
                    self.request_folder(session_id, path, cx);
                }
            }
        } else {
            self.tab_body = TabBody::File;
            self.open_file(session_id, path, cx);
        }
        cx.notify();
    }

    /// Opens (or brings to the front) a file tab; in a narrow pane the Files overlay
    /// gives way to the editor.
    fn open_file(&mut self, session_id: &str, path: &str, cx: &mut Context<Self>) {
        self.front = Front::File;
        if self
            .followed_path
            .as_ref()
            .is_some_and(|(_, followed)| followed == path)
        {
            self.followed_path = None;
        }
        if !self.files_dock() {
            self.files_open = Some(false);
        }
        self.dispatch(
            CodeCommand::OpenFile {
                session_id: session_id.to_owned(),
                path: path.to_owned(),
            },
            cx,
        );
    }

    /// Sends the find box's text; the runtime answers with the matching paths.
    pub(super) fn find_files(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.selected.clone() else {
            return;
        };
        let query = self.find.read(cx).value().trim().to_owned();
        self.dispatch(CodeCommand::FindFiles { session_id, query }, cx);
    }

    pub(super) fn files_pane(
        &mut self,
        session: &CodeSessionSummary,
        overlay: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let view = self.files_view(&session.id, cx);
        let query = self.find.read(cx).value().trim().to_lowercase();
        let mut header = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .px(t.space.small)
            .pt(t.space.small)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Files"),
            );
        if overlay {
            header = header.child(
                design::button("code-close-files", "Close", cx)
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.files_open = Some(false);
                        cx.notify();
                    })),
            );
        }
        let find = div().w_full().min_w_0().px(t.space.compact).child(
            Input::new(&self.find)
                .id("code-find-file")
                .aria_label("Find a file by name")
                .w_full(),
        );
        let mut body = v_flex().w_full().min_w_0().gap(t.space.compact).child(find);
        if query.is_empty() {
            if let Some(board) = session
                .device
                .as_ref()
                .and_then(sovra_core::code::DeviceTarget::board)
            {
                body = body.child(
                    design::button("code-board-pins", "", cx)
                        .ghost()
                        .w_full()
                        .icon(IconName::Cpu)
                        .accessibility_label(format!("Pins of the {}", board.name))
                        .tooltip("A reference drawing of the board's pins")
                        .selected(self.front == Front::Pins)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Body, cx)
                                .child("Board pins"),
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.front = Front::Pins;
                            if !view.files_dock() {
                                view.files_open = Some(false);
                            }
                            cx.notify();
                        })),
                );
            }
            // The tree first, as in any editor; the helper's changes fold into one line
            // underneath so they never push the project out of view.
            body = body.child(self.tree(&view, &session.id, "", cx));
            if !view.changes.is_empty() {
                let shown = self.changes_list == ChangesList::Shown;
                body = body.child(
                    design::button(
                        "code-changes-toggle",
                        format!("{} changed by the helper", view.changes.len()),
                        cx,
                    )
                    .ghost()
                    .w_full()
                    .icon(if shown {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .selected(shown)
                    .toggled(shown)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.changes_list = match view.changes_list {
                            ChangesList::Folded => ChangesList::Shown,
                            ChangesList::Shown => ChangesList::Folded,
                        };
                        cx.notify();
                    })),
                );
                if shown {
                    for change in view.changes.iter().rev() {
                        body = body.child(Self::change_row(&session.id, change, &view, cx));
                    }
                }
            }
            if view
                .folders
                .get("")
                .is_some_and(|listing| listing.items.is_empty())
            {
                body = body.child(caption("This folder is empty.", cx));
            }
        } else {
            match view.found.as_ref() {
                Some(found) if found.query.trim().to_lowercase() == query => {
                    if found.paths.is_empty() {
                        body = body.child(caption("No file has that in its name.", cx));
                    }
                    for path in &found.paths {
                        body = body.child(Self::found_row(&session.id, path, &view, cx));
                    }
                    if found.truncated {
                        body = body.child(caption(
                            "Only the first matches are shown; type more of the name.",
                            cx,
                        ));
                    }
                }
                _ => body = body.child(caption("Looking…", cx)),
            }
        }
        if let Some((path, message)) = &view.error {
            body = body.child(
                div()
                    .id("code-files-error")
                    .role(Role::Alert)
                    .test_support()
                    .aria_label(message.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().danger)
                    .child(format!("{}: {message}", file_name(path))),
            );
        }
        v_flex()
            .id("code-files")
            .test_support()
            .role(Role::Group)
            .aria_label(readout::FILES)
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.small)
            .sovra_surface(Surface::Chrome, cx)
            .child(header)
            .child(
                div()
                    .id("code-files-scroll")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .test_support()
                    .px(t.space.compact)
                    .pb(t.space.small)
                    .child(body),
            )
            .into_any_element()
    }

    /// One folder's entries, with expanded folders nested underneath.
    fn tree(
        &self,
        view: &FilesView,
        session_id: &str,
        folder: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = design::tokens(cx);
        let mut column = v_flex().w_full().min_w_0();
        let Some(listing) = view.folders.get(folder) else {
            return column.child(caption("Loading…", cx));
        };
        for entry in &listing.items {
            let name = file_name(&entry.path).to_owned();
            let expanded = entry.is_folder
                && self
                    .expanded_folders
                    .contains(&folder_key(session_id, &entry.path));
            let changed = view.changed.contains(&entry.path);
            let colour = match view.states.get(&entry.path) {
                _ if changed => Some(cx.theme().warning),
                Some(FileState::Added | FileState::Untracked) => Some(t.diff.added_text),
                Some(FileState::Deleted) => Some(t.diff.removed_text),
                Some(FileState::Conflicted) => Some(cx.theme().danger),
                Some(
                    FileState::Modified
                    | FileState::Renamed
                    | FileState::Copied
                    | FileState::TypeChanged,
                ) => Some(cx.theme().warning),
                Some(FileState::Unchanged) | None => None,
            };
            let icon = if entry.is_folder {
                if expanded {
                    IconName::FolderOpen
                } else {
                    IconName::Folder
                }
            } else {
                IconName::File
            };
            let id: SharedString = format!("code-file-{}", entry.path).into();
            let path = entry.path.clone();
            let sid = session_id.to_owned();
            let is_folder = entry.is_folder;
            let mut label = div()
                .flex_1()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Body, cx)
                .child(name.clone());
            if let Some(colour) = colour {
                label = label.text_color(colour);
            }
            column = column.child(
                design::button(id, "", cx)
                    .ghost()
                    .w_full()
                    .icon(icon)
                    .accessibility_label(if is_folder {
                        format!("Folder {name}")
                    } else {
                        format!("Open {name}")
                    })
                    .selected(!is_folder && view.active.as_deref() == Some(entry.path.as_str()))
                    .toggled(!is_folder && view.active.as_deref() == Some(entry.path.as_str()))
                    .child(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.file_clicked(&sid, &path, is_folder, cx);
                    })),
            );
            if expanded {
                column =
                    column.child(div().w_full().min_w_0().pl(t.space.medium).child(self.tree(
                        view,
                        session_id,
                        &entry.path,
                        cx,
                    )));
            }
        }
        if listing.truncated {
            column = column.child(caption("Only the first entries are shown.", cx));
        }
        column
    }

    /// One file the helper changed this session; opening it shows the change first.
    fn change_row(
        session_id: &str,
        change: &FileChange,
        view: &FilesView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id: SharedString = format!("code-change-{}", change.path).into();
        let sid = session_id.to_owned();
        let target = change.path.clone();
        let summary = if change.created {
            format!("new · +{}", change.added)
        } else {
            format!("+{} −{}", change.added, change.removed)
        };
        design::button(id, "", cx)
            .ghost()
            .w_full()
            .icon(IconName::Pencil)
            .accessibility_label(format!("See the change to {}", file_name(&change.path)))
            .selected(view.active.as_deref() == Some(change.path.as_str()))
            .toggled(view.active.as_deref() == Some(change.path.as_str()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Body, cx)
                    .child(change.path.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(summary),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.tab_body = TabBody::Changes;
                view.open_file(&sid, &target, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn found_row(
        session_id: &str,
        path: &str,
        view: &FilesView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id: SharedString = format!("code-found-{path}").into();
        let sid = session_id.to_owned();
        let target = path.to_owned();
        design::button(id, "", cx)
            .ghost()
            .w_full()
            .icon(IconName::File)
            .accessibility_label(format!("Open {}", file_name(path)))
            .selected(view.active.as_deref() == Some(path))
            .toggled(view.active.as_deref() == Some(path))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Body, cx)
                    .child(path.to_owned()),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.open_file(&sid, &target, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The file tabs and the editor showing the front one; `None` while no file is
    /// open. `beside_chat` is whether the conversation is also on screen.
    pub(super) fn editor_pane(
        &mut self,
        session: &CodeSessionSummary,
        beside_chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let shell = self.shell.upgrade()?;
        let open = shell
            .read(cx)
            .state
            .code
            .files
            .get(&session.id)
            .and_then(|files| {
                let active = files.active.clone()?;
                let tabs: Vec<String> = files.open.iter().map(|file| file.path.clone()).collect();
                Some((tabs, active))
            });
        let Some((tabs, active)) = open else {
            return Some(Self::empty_editor(beside_chat, cx));
        };
        let key = (session.id.clone(), active.clone());
        if self.editor.as_ref().is_none_or(|open| open.key != key) {
            // Built once per shown file: a new state takes the file's language, and the
            // text is set outside the undo history so it reads as the file, not an edit.
            let text = shell
                .read(cx)
                .state
                .code
                .files
                .get(&session.id)
                .and_then(|files| files.active_file())
                .map(|file| file.text.clone())
                .unwrap_or_default();
            let language = language_for(&active);
            let state = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(language)
                    .line_number(true)
                    .soft_wrap(false)
            });
            // Unsaved edits survive a tab switch or the file being read again.
            let (loaded, shown) = match self.unsaved.get(&key) {
                Some(unsaved) => (unsaved.loaded.clone(), unsaved.text.clone()),
                None => (text.clone(), text),
            };
            state.update(cx, |state, cx| state.set_value(shown, window, cx));
            let changes = cx.subscribe(&state, |view, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.editor_changed(&state, cx);
                }
            });
            self.editor = Some(OpenEditor {
                key: key.clone(),
                state,
                loaded,
                _changes: changes,
            });
        }
        let editor = self.editor.as_ref().map(|open| open.state.clone())?;
        let dirty = self.unsaved.contains_key(&key);
        let save_error = self
            .files_view(&session.id, cx)
            .error
            .clone()
            .filter(|(path, _)| *path == active)
            .map(|(_, message)| message);
        let is_drawing = language_for(&active) == "xml" && active.to_lowercase().ends_with(".svg");
        // Markdown reads as a page, as a drawing shows as a picture; Source is one click.
        let is_markdown = language_for(&active) == "markdown";
        let previewable = is_drawing || is_markdown;
        let change = self
            .files_view(&session.id, cx)
            .changes
            .iter()
            .find(|change| change.path == active)
            .cloned();
        let shows_changes = change.is_some() && self.tab_body == TabBody::Changes;
        // What the middle shows, as text: a phone and a screen reader read the file or
        // the change through this, since the editor's own value is never reported.
        let file_label = shell
            .read(cx)
            .state
            .code
            .files
            .get(&session.id)
            .and_then(|files| files.active_file())
            .map_or_else(
                || active.clone(),
                |file| readout::file_text(&active, &file.text),
            );
        // One line. A wrapped bar was taller than the editor, so the picture was
        // laid out under the page. The file name shrinks; the switches stay.
        let mut row = h_flex()
            .id("code-file-tabs")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_nowrap()
            .flex_shrink_0()
            .overflow_hidden()
            .items_center()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact)
            .border_b_1()
            .border_color(cx.theme().border);
        for path in &tabs {
            let name = file_name(path).to_owned();
            let selected = *path == active;
            let unsaved = self
                .unsaved
                .contains_key(&(session.id.clone(), path.clone()));
            let label = if unsaved {
                format!("● {name}")
            } else {
                name.clone()
            };
            let tab_id: SharedString = format!("code-file-tab-{path}").into();
            let sid = session.id.clone();
            let target = path.clone();
            row = row.child(
                div().min_w_0().flex_shrink_1().overflow_hidden().child(
                    design::button(tab_id, label, cx)
                        .ghost()
                        .selected(selected)
                        .toggled(selected)
                        .max_w_full()
                        .tooltip(if unsaved {
                            format!("{path} (not saved)")
                        } else {
                            path.clone()
                        })
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.open_file(&sid, &target, cx);
                            cx.notify();
                        })),
                ),
            );
            if selected {
                let close_id: SharedString = format!("code-file-tab-close-{path}").into();
                let sid = session.id.clone();
                let target = path.clone();
                row = row.child(
                    design::button(close_id, "", cx)
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label(format!("Close {name}"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.dispatch(
                                CodeCommand::CloseFile {
                                    session_id: sid.clone(),
                                    path: target.clone(),
                                },
                                cx,
                            );
                        })),
                );
            }
        }
        if dirty {
            row = row.child(
                design::primary_button("code-file-save", "Save", cx)
                    .icon(IconName::Check)
                    .tooltip(if cfg!(target_os = "macos") {
                        "Save this file (⌘S)"
                    } else {
                        "Save this file (Ctrl+S)"
                    })
                    .on_click(cx.listener(|view, _, _, cx| view.save_open_file(cx))),
            );
        }
        if change.is_some() {
            row = row.child(
                design::button(
                    "code-show-changes",
                    if shows_changes { "File" } else { "Changes" },
                    cx,
                )
                .ghost()
                .icon(if shows_changes {
                    IconName::File
                } else {
                    IconName::Pencil
                })
                .tooltip("Switch between the file and what the helper changed in it")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.tab_body = match view.tab_body {
                        TabBody::File => TabBody::Changes,
                        TabBody::Changes => TabBody::File,
                    };
                    cx.notify();
                })),
            );
        }
        if previewable {
            let shows_source = self.drawing == Drawing::Source;
            row = row.child(
                design::button(
                    "code-drawing-source",
                    match (shows_source, is_drawing) {
                        (true, true) => "Picture",
                        (true, false) => "Page",
                        (false, _) => "Source",
                    },
                    cx,
                )
                .ghost()
                .icon(if shows_source {
                    IconName::Eye
                } else {
                    IconName::Code
                })
                .tooltip(if is_drawing {
                    "Switch between the drawing and the SVG text behind it"
                } else {
                    "Switch between the page and the Markdown text behind it"
                })
                .on_click(cx.listener(|view, _, _, cx| {
                    view.drawing = match view.drawing {
                        Drawing::Picture => Drawing::Source,
                        Drawing::Source => Drawing::Picture,
                    };
                    cx.notify();
                })),
            );
        }
        if !beside_chat {
            row = row.child(div().flex_1().min_w_0()).child(
                design::button("code-show-chat", "Chat", cx)
                    .ghost()
                    .icon(IconName::PanelRightOpen)
                    .accessibility_label("Back to the conversation")
                    .tooltip("Back to the conversation; the file stays open in its tab")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.front = Front::Chat;
                        cx.notify();
                    })),
            );
        }
        Some(
            v_flex()
                .id("code-editor-pane")
                .test_support()
                .role(Role::Group)
                .aria_label(readout::VIEWER)
                .flex_1()
                .w_full()
                .h_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(row)
                .children(save_error.map(|message| {
                    div()
                        .id("code-file-error")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .px(t.space.small)
                        .py(t.space.compact)
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(cx.theme().danger)
                        .child(message)
                }))
                .child(if let Some(change) = change.filter(|_| shows_changes) {
                    div()
                        .id("code-changes")
                        .test_support()
                        .role(Role::Figure)
                        .aria_label(readout::change_text(&change))
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .bg(t.code_background)
                        .py(t.space.compact)
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(cx.theme().mono_font_size)
                        .child(diff_rows(&change, cx))
                } else if is_markdown && self.drawing == Drawing::Picture {
                    let text = shell
                        .read(cx)
                        .state
                        .code
                        .files
                        .get(&session.id)
                        .and_then(|files| files.active_file())
                        .map(|file| file.text.clone())
                        .unwrap_or_default();
                    div()
                        .id("code-preview")
                        .test_support()
                        .role(Role::Code)
                        .aria_label(file_label)
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(t.space.large)
                        .child(
                            div()
                                .w_full()
                                .max_w(t.layout.reading_width)
                                .min_w_0()
                                .child(crate::agui_widgets::agent_markdown(
                                    SharedString::from(format!("code-preview-{active}")),
                                    &text,
                                )),
                        )
                } else if is_drawing && self.drawing == Drawing::Picture {
                    let bytes = shell
                        .read(cx)
                        .state
                        .code
                        .files
                        .get(&session.id)
                        .and_then(|files| files.active_file())
                        .map(|file| file.text.clone().into_bytes())
                        .unwrap_or_default();
                    // GPUI rasterises the SVG itself; a broken file shows nothing rather
                    // than failing, and Source still has the text.
                    div()
                        .id("code-drawing")
                        .test_support()
                        .role(Role::Image)
                        .aria_label(readout::drawing_label(file_name(&active)))
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .p(t.space.medium)
                        .bg(t.code_background)
                        .child(
                            img(Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)))
                                .w_full()
                                .h_full()
                                .max_h(t.diff.drawing_max_height),
                        )
                } else {
                    div()
                        .id("code-editor")
                        .test_support()
                        .role(Role::Code)
                        .aria_label(file_label)
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(
                            Editor::new(&editor)
                                .appearance(false)
                                .bordered(false)
                                .aria_label(file_name(&active).to_owned())
                                .h(relative(1.)),
                        )
                })
                .into_any_element(),
        )
    }

    /// The middle of the workspace before any file is open: what to do, in a sentence.
    fn empty_editor(beside_chat: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut body = v_flex()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .p(t.space.large)
            .child(
                div()
                    .id("code-editor-empty-title")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(NOTHING_OPEN)
                    .sovra_text(TextRole::SectionTitle, cx)
                    .text_color(t.text_secondary)
                    .child(NOTHING_OPEN),
            )
            .child(
                div()
                    .whitespace_normal()
                    .text_center()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(if beside_chat {
                        "Say what you want on the right. Files the helper writes appear under Files; click one to read it here."
                    } else {
                        "Click a file under Files to read it here."
                    }),
            );
        if !beside_chat {
            body = body.child(
                design::button("code-show-chat", "Chat", cx)
                    .ghost()
                    .icon(IconName::PanelRightOpen)
                    .accessibility_label("Back to the conversation")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.front = Front::Chat;
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .id("code-editor-empty")
            .test_support()
            .role(Role::Group)
            .aria_label(readout::VIEWER)
            .size_full()
            .min_w_0()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(body)
            .into_any_element()
    }

    /// The board's pin maps where the editor would be; `None` without a board.
    pub(super) fn pins_pane(
        &mut self,
        session: &CodeSessionSummary,
        beside_chat: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let board = session
            .device
            .as_ref()
            .and_then(sovra_core::code::DeviceTarget::board)?;
        let mut row = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Body, cx)
                    .child(format!("Pins · {}", board.name)),
            )
            .child(
                design::button("code-close-pins", "", cx)
                    .ghost()
                    .icon(IconName::Close)
                    .accessibility_label("Close the pins")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.front = Front::Chat;
                        cx.notify();
                    })),
            );
        if !beside_chat {
            row = row.child(
                design::button("code-show-chat", "Chat", cx)
                    .ghost()
                    .icon(IconName::PanelRightOpen)
                    .accessibility_label("Back to the conversation")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.front = Front::Chat;
                        cx.notify();
                    })),
            );
        }
        let maps = crate::raspberry_pi_gpio_view::render_pin_maps(
            board,
            "code",
            self.pin_selection.as_ref(),
            |view: &mut Self, service, map, pin, cx| {
                view.pin_selection = Some((service, map, pin));
                cx.notify();
            },
            cx,
        );
        Some(
            v_flex()
                .id("code-pins-pane")
                .test_support()
                .size_full()
                .min_w_0()
                .min_h_0()
                .child(row)
                .child(
                    div()
                        .id("code-pins-scroll")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .test_support()
                        .p(t.space.medium)
                        .child(div().w_full().max_w(t.layout.reading_width).child(maps)),
                )
                .into_any_element(),
        )
    }
}

fn caption(text: &'static str, cx: &App) -> Div {
    let t = design::tokens(cx);
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .px(t.space.small)
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(text)
}

/// The editor for the file in front, and the text it was loaded from: a save
/// replaces the file only while the file on disk still holds that text.
pub(super) struct OpenEditor {
    pub(super) key: (String, String),
    pub(super) state: gpui_kit::Entity<EditorState>,
    loaded: String,
    _changes: Subscription,
}

/// An edit not saved yet: the file as it was when editing began, and the new text.
pub(super) struct Unsaved {
    loaded: String,
    text: String,
}

impl CodeView {
    fn editor_changed(&mut self, state: &gpui_kit::Entity<EditorState>, cx: &mut Context<Self>) {
        let Some(open) = self.editor.as_ref().filter(|open| open.state == *state) else {
            return;
        };
        let text = state.read(cx).value().to_string();
        let was_dirty = self.unsaved.contains_key(&open.key);
        if text == open.loaded {
            self.unsaved.remove(&open.key);
        } else {
            self.unsaved.insert(
                open.key.clone(),
                Unsaved {
                    loaded: open.loaded.clone(),
                    text,
                },
            );
        }
        if was_dirty != self.unsaved.contains_key(&open.key) {
            cx.notify();
        }
    }

    /// Saves the file in front if it has edits; the runtime refuses when the file
    /// changed on disk since it was loaded, so nobody's work is overwritten.
    pub(super) fn save_open_file(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.editor else {
            return;
        };
        let Some(unsaved) = self.unsaved.get(&open.key) else {
            return;
        };
        let (session_id, path) = open.key.clone();
        let command = CodeCommand::SaveFile {
            session_id,
            path,
            expected: unsaved.loaded.clone(),
            text: unsaved.text.clone(),
        };
        self.dispatch(command, cx);
    }

    /// The file on disk now holds `text`: later saves start from it, and the tab is
    /// clean unless more was typed since.
    pub(super) fn file_saved(&mut self, session_id: &str, path: &str, text: &str) {
        let key = (session_id.to_owned(), path.to_owned());
        if let Some(open) = self.editor.as_mut().filter(|open| open.key == key) {
            text.clone_into(&mut open.loaded);
        }
        if let Some(unsaved) = self.unsaved.get_mut(&key) {
            if unsaved.text == text {
                self.unsaved.remove(&key);
            } else {
                text.clone_into(&mut unsaved.loaded);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::language_for;

    #[test]
    fn languages_follow_the_file_name() {
        assert_eq!(language_for("src/main.rs"), "rust");
        assert_eq!(language_for("web/app.tsx"), "typescript");
        assert_eq!(language_for("README.md"), "markdown");
        assert_eq!(language_for("deploy/Dockerfile"), "dockerfile");
        assert_eq!(language_for("Justfile"), "make");
        assert_eq!(language_for("logo.svg"), "xml");
        assert_eq!(language_for("notes.txt"), "txt");
        assert_eq!(language_for("LICENSE"), "");
    }
}
