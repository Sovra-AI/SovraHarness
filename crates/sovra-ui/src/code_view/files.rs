//! The Files side of the Code workspace: the project's folders as a tree with git's
//! colours, a find-a-file box, editable file tabs and the editor that shows them.
//! The listings and texts live in the shell's state; this only renders and asks.

use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Editor, EditorState, Input, InputEvent},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div, relative,
};
use sovra_core::code::{
    CodeCommand, CodeSessionSummary, FileState, FolderEntry, Found, FoundFiles,
};

use super::{CodeView, Front};
use crate::design::{self, SovraStyled as _, Surface, TextRole};

pub(super) struct EditorBuffer {
    pub(super) input: Entity<EditorState>,
    pub(super) saved: String,
    pub(super) dirty: bool,
    pub(super) saving: bool,
    pub(super) incoming: Option<String>,
    pub(super) error: Option<String>,
    _events: Subscription,
}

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
    pub(super) fn files_view(&self, session_id: &str, cx: &App) -> FilesView {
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
        match state.files.get(session_id) {
            Some(files) => FilesView {
                folders: files.folders.clone(),
                found: files.found.clone(),
                error: files.error.clone(),
                active: files.active.clone(),
                states,
            },
            None => FilesView {
                states,
                ..FilesView::default()
            },
        }
    }

    /// Asks for a folder's listing once; a later answer or failure shows in the pane.
    /// `listed` is whether the state already has it (the caller knows where the state
    /// is readable: the shell may be mid-update when an event arrives).
    pub(super) fn request_folder(
        &mut self,
        session_id: &str,
        path: &str,
        listed: bool,
        cx: &mut Context<Self>,
    ) {
        let key = folder_key(session_id, path);
        if listed || self.requested_folders.contains(&key) {
            return;
        }
        self.requested_folders.insert(key);
        self.dispatch(
            CodeCommand::ListFolder {
                session_id: session_id.to_owned(),
                path: path.to_owned(),
            },
            cx,
        );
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
                self.requested_folders.remove(&folder_key(session_id, path));
                self.request_folder(session_id, path, false, cx);
            }
        } else {
            self.open_file(session_id, path, cx);
        }
        cx.notify();
    }

    pub(super) fn save_editor(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active(cx) else {
            return;
        };
        let Some(path) = self.shell.upgrade().and_then(|shell| {
            shell
                .read(cx)
                .state
                .code
                .files
                .get(&session.id)
                .and_then(|files| files.active.clone())
        }) else {
            return;
        };
        let Some(buffer) = self.editors.get_mut(&(session.id.clone(), path.clone())) else {
            return;
        };
        if !buffer.dirty || buffer.saving {
            return;
        }
        let command = CodeCommand::SaveFile {
            session_id: session.id,
            path,
            expected: buffer.saved.clone(),
            text: buffer.input.read(cx).value().to_string(),
        };
        match cx
            .global::<crate::RuntimeClient>()
            .0
            .send(sovra_core::Command::Code(command))
        {
            Ok(()) => {
                buffer.saving = true;
                buffer.error = None;
            }
            Err(error) => buffer.error = Some(error.to_string()),
        }
        cx.notify();
    }

    fn reload_editor(&mut self, key: &(String, String), cx: &mut Context<Self>) {
        self.confirm_reload = None;
        self.editors.remove(key);
        self.open_file(&key.0, &key.1, cx);
        cx.notify();
    }

    /// Opens (or brings to the front) a file tab; in a narrow pane the Files overlay
    /// gives way to the editor.
    fn open_file(&mut self, session_id: &str, path: &str, cx: &mut Context<Self>) {
        let full = self.shell.upgrade().is_some_and(|shell| {
            shell
                .read(cx)
                .state
                .code
                .files
                .get(session_id)
                .is_some_and(|files| {
                    files.open.len() >= sovra_core::code::MAX_OPEN_FILES
                        && !files.open.iter().any(|file| file.path == path)
                })
        });
        if full {
            self.notice =
                Some("Close a file tab before opening another one. Your edits are kept.".into());
            cx.notify();
            return;
        }
        self.front = Front::File;
        if !self.width_class.fits_side_pane() {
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

    fn refresh_files(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.active(cx) {
            let prefix = format!("{}\n", session.id);
            self.expanded_folders
                .retain(|key| !key.starts_with(&prefix));
            self.requested_folders
                .retain(|key| !key.starts_with(&prefix));
            self.request_folder(&session.id, "", false, cx);
            cx.notify();
        }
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
        header = header.child(
            design::button("code-refresh-files", "", cx)
                .ghost()
                .icon(IconName::RefreshCw)
                .accessibility_label("Refresh files")
                .tooltip("Refresh files")
                .on_click(cx.listener(|view, _, _, cx| view.refresh_files(cx))),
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
            body = body.child(self.tree(&view, &session.id, "", cx));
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
            let colour = match view.states.get(&entry.path) {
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
        let (tabs, active) = {
            let files = shell.read(cx).state.code.files.get(&session.id)?;
            let active = files.active.clone()?;
            let tabs: Vec<String> = files.open.iter().map(|file| file.path.clone()).collect();
            (tabs, active)
        };
        let key = (session.id.clone(), active.clone());
        if !self.editors.contains_key(&key) {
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
            let input = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(language)
                    .line_number(true)
                    .soft_wrap(false)
            });
            input.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
            let changed = key.clone();
            let events = cx.subscribe(&input, move |view, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(buffer) = view.editors.get_mut(&changed) {
                        buffer.dirty = input.read(cx).value().as_str() != buffer.saved;
                    }
                    cx.notify();
                }
            });
            self.editors.insert(
                key.clone(),
                EditorBuffer {
                    input,
                    saved: text,
                    dirty: false,
                    saving: false,
                    incoming: None,
                    error: None,
                    _events: events,
                },
            );
        }
        let buffer = self.editors.get_mut(&key)?;
        if let Some(text) = buffer.incoming.take()
            && !buffer.dirty
        {
            buffer.saved.clone_from(&text);
            buffer
                .input
                .update(cx, |state, cx| state.set_value(text, window, cx));
        }
        let editor = buffer.input.clone();
        let dirty = buffer.dirty;
        let saving = buffer.saving;
        let error = buffer.error.clone();
        let mut row = h_flex()
            .id("code-file-tabs")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact)
            .border_b_1()
            .border_color(cx.theme().border);
        for path in &tabs {
            let changed = self
                .editors
                .get(&(session.id.clone(), path.clone()))
                .is_some_and(|buffer| buffer.dirty);
            let name = format!("{}{}", file_name(path), if changed { " •" } else { "" });
            let selected = *path == active;
            let tab_id: SharedString = format!("code-file-tab-{path}").into();
            let sid = session.id.clone();
            let target = path.clone();
            row = row.child(
                design::button(tab_id, name.clone(), cx)
                    .ghost()
                    .selected(selected)
                    .tooltip(path.clone())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.open_file(&sid, &target, cx);
                        cx.notify();
                    })),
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
                        .disabled(dirty || saving)
                        .tooltip(if dirty {
                            "Save or reload your edits before closing"
                        } else {
                            "Close file"
                        })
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
        if !beside_chat {
            row = row.child(div().flex_1().min_w_0()).child(
                design::button("code-file-back-to-chat", "OpenCode", cx)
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
        let mut controls = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .px(t.space.small)
            .py(t.space.compact)
            .child(
                div()
                    .id("code-editor-status")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(if saving {
                        "Saving…"
                    } else if dirty {
                        "Unsaved changes"
                    } else {
                        "Saved"
                    }),
            )
            .child(
                design::button("code-save-file", "Save", cx)
                    .disabled(!dirty || saving)
                    .on_click(cx.listener(|view, _, _, cx| view.save_editor(cx))),
            );
        let reload_key = key.clone();
        controls = controls.child(
            design::button("code-reload-file", "Reload", cx)
                .ghost()
                .disabled(saving)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view
                        .editors
                        .get(&reload_key)
                        .is_some_and(|buffer| buffer.dirty)
                    {
                        view.confirm_reload = Some(reload_key.clone());
                        cx.notify();
                    } else {
                        view.reload_editor(&reload_key, cx);
                    }
                })),
        );
        let mut pane = v_flex()
            .id("code-editor-pane")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .child(row.flex_shrink_0())
            .child(controls.flex_shrink_0())
            .child(
                div()
                    .id("code-editor")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .min_h(t.layout.control_height)
                    .overflow_hidden()
                    .child(
                        Editor::new(&editor)
                            .appearance(false)
                            .bordered(false)
                            .aria_label(format!("Edit {}", file_name(&active)))
                            .h(relative(1.)),
                    ),
            );
        if let Some(error) = error {
            pane = pane.child(
                div()
                    .id("code-editor-error")
                    .test_support()
                    .whitespace_normal()
                    .p(t.space.small)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().danger)
                    .child(error),
            );
        }
        if self.confirm_reload.as_ref() == Some(&key) {
            let discard_key = key.clone();
            pane = pane.child(
                v_flex()
                    .id("code-discard-confirmation")
                    .test_support()
                    .w_full()
                    .gap(t.space.small)
                    .p(t.space.small)
                    .child("Discard your unsaved edits and reload this file?")
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::button("code-cancel-reload", "Keep editing", cx).on_click(
                                    cx.listener(|view, _, _, cx| {
                                        view.confirm_reload = None;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                design::button("code-discard-reload", "Discard and reload", cx)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.reload_editor(&discard_key, cx);
                                    })),
                            ),
                    ),
            );
        }
        Some(pane.into_any_element())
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
