//! The File explorer: a folder tree for a folder the person chose.
//!
//! Listing and opening go out as commands. This view only draws the answer.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div,
};
use sovra_core::code::FolderEntry;
use sovra_core::file_explorer::{ExplorerCommand, ExplorerEvent};
use sovra_core::{Command, Event};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, TextRole};
use crate::shell::Shell;

enum Pending {
    List(u64),
    Open(u64),
}

pub(crate) struct FileExplorer {
    open: bool,
    root: Option<String>,
    here: String,
    entries: Vec<FolderEntry>,
    text: Option<String>,
    notice: String,
    listed: bool,
    next_request: u64,
    pending: Option<Pending>,
    picker: Option<Task<()>>,
}

impl Default for FileExplorer {
    fn default() -> Self {
        Self {
            open: false,
            root: None,
            here: String::new(),
            entries: Vec::new(),
            text: None,
            notice: String::new(),
            listed: false,
            next_request: 0,
            pending: None,
            picker: None,
        }
    }
}

impl FileExplorer {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
    }

    fn apply(&mut self, event: &ExplorerEvent) {
        match event {
            ExplorerEvent::Listed { request_id, result } => {
                if !matches!(self.pending, Some(Pending::List(id)) if id == *request_id) {
                    return;
                }
                self.pending = None;
                self.listed = true;
                self.text = None;
                match result {
                    Ok(found) => {
                        self.entries.clone_from(&found.items);
                        self.notice.clear();
                    }
                    Err(message) => {
                        self.entries.clear();
                        self.notice.clone_from(message);
                    }
                }
            }
            ExplorerEvent::Opened { request_id, result } => {
                if !matches!(self.pending, Some(Pending::Open(id)) if id == *request_id) {
                    return;
                }
                self.pending = None;
                match result {
                    Ok(text) => {
                        self.text = Some(text.clone());
                        self.notice.clear();
                    }
                    Err(message) => {
                        self.text = None;
                        self.notice.clone_from(message);
                    }
                }
            }
        }
    }

    fn request(&mut self, command: ExplorerCommand, cx: &mut Context<Shell>) {
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::FileExplorer(command));
        cx.notify();
    }
}

impl Shell {
    pub(crate) fn open_file_explorer(&mut self, cx: &mut Context<Self>) {
        self.file_explorer.open = true;
        cx.notify();
    }

    /// The same path the folder picker uses once the person has chosen a folder.
    pub fn use_explorer_folder(&mut self, root: &Path, cx: &mut Context<Self>) {
        self.file_explorer.open = true;
        self.file_explorer.root = Some(root.to_string_lossy().into_owned());
        self.file_explorer.here.clear();
        self.file_explorer.text = None;
        self.file_explorer.entries.clear();
        self.file_explorer.listed = false;
        self.file_explorer.notice.clear();
        self.list_here(cx);
    }

    pub(crate) fn choose_explorer_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose a folder".into()),
        });
        self.file_explorer.picker = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |shell, _, cx| {
                if let Ok(Ok(Some(paths))) = result
                    && let Some(path) = paths.into_iter().next()
                {
                    shell.use_explorer_folder(&path, cx);
                }
            });
        }));
    }

    pub(crate) fn apply_file_explorer(&mut self, event: &Event) {
        if let Event::FileExplorer(event) = event {
            self.file_explorer.apply(event);
        }
    }

    fn list_here(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.file_explorer.root.clone() else {
            return;
        };
        self.file_explorer.next_request = self.file_explorer.next_request.wrapping_add(1);
        let request_id = self.file_explorer.next_request;
        let relative = self.file_explorer.here.clone();
        self.file_explorer.pending = Some(Pending::List(request_id));
        self.file_explorer.request(
            ExplorerCommand::List {
                request_id,
                root,
                relative,
            },
            cx,
        );
    }

    fn open_entry(&mut self, path: &str, is_folder: bool, cx: &mut Context<Self>) {
        if is_folder {
            self.file_explorer.here = path.to_owned();
            self.file_explorer.text = None;
            self.list_here(cx);
            return;
        }
        let Some(root) = self.file_explorer.root.clone() else {
            return;
        };
        self.file_explorer.next_request = self.file_explorer.next_request.wrapping_add(1);
        let request_id = self.file_explorer.next_request;
        self.file_explorer.pending = Some(Pending::Open(request_id));
        self.file_explorer.request(
            ExplorerCommand::Open {
                request_id,
                root,
                relative: path.to_owned(),
            },
            cx,
        );
    }

    fn explorer_up(&mut self, cx: &mut Context<Self>) {
        self.file_explorer.here = parent(&self.file_explorer.here);
        self.file_explorer.text = None;
        self.list_here(cx);
    }
}

fn parent(path: &str) -> String {
    match path.rfind('/') {
        Some(index) => path[..index].to_owned(),
        None => String::new(),
    }
}

fn entry_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let explorer = &shell.file_explorer;
    let mut page = v_flex()
        .id("file-explorer-page")
        .test_support()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_y_scroll()
        .p(t.space.medium)
        .gap(t.space.small)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("File explorer"),
        );
    if explorer.root.is_none() {
        return page.child(
            design::button("file-explorer-choose", "Choose a folder", cx).on_click(
                cx.listener(|shell, _, window, cx| shell.choose_explorer_folder(window, cx)),
            ),
        );
    }
    if !explorer.here.is_empty() {
        page = page.child(
            design::button("file-explorer-up", "Up", cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.explorer_up(cx))),
        );
    }
    if !explorer.notice.is_empty() {
        page = page.child(
            div()
                .id("file-explorer-notice")
                .test_support()
                .sovra_text(TextRole::Body, cx)
                .child(explorer.notice.clone()),
        );
    }
    if explorer.listed && explorer.entries.is_empty() && explorer.pending.is_none() {
        page = page.child(
            div()
                .id("file-explorer-empty")
                .test_support()
                .aria_label("This folder is empty.")
                .sovra_text(TextRole::Body, cx)
                .child("This folder is empty."),
        );
    }
    for (index, entry) in explorer.entries.iter().enumerate() {
        let kind = if entry.is_folder { "Folder" } else { "File" };
        let label = format!("{kind} {}", entry_name(&entry.path));
        let path = entry.path.clone();
        let is_folder = entry.is_folder;
        let icon = if is_folder {
            IconName::Folder
        } else {
            IconName::File
        };
        page = page.child(
            design::button(("file-explorer-entry", index), label, cx)
                .icon(icon)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.open_entry(&path, is_folder, cx);
                })),
        );
    }
    if let Some(text) = &explorer.text {
        page = page.child(
            div()
                .id("file-explorer-text")
                .test_support()
                .w_full()
                .max_w(t.layout.reading_width)
                .mx_auto()
                .min_w_0()
                .whitespace_normal()
                .aria_label(text.clone())
                .sovra_text(TextRole::Body, cx)
                .child(text.clone()),
        );
    }
    page
}
