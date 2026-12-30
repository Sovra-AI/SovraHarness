//! Read only the selected project's saved words. No document URL, external
//! editor, embedded image or other active content is opened by the reader.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::text::TextView;
use gpui_kit::{ClipboardItem, ImageSource};
use sovra_core::projects::{FileScope, ProjectEvent, SourcePage, SourceView};

use super::*;

/// Where the reader was opened from.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum OpenedFrom {
    #[default]
    Project,
    Files,
    Artifacts,
}

impl OpenedFrom {
    const fn of(panel: Panel) -> Self {
        match panel {
            Panel::Saved => Self::Artifacts,
            Panel::Sources => Self::Files,
            _ => Self::Project,
        }
    }

    const fn panel(self) -> Panel {
        match self {
            Self::Project => Panel::Closed,
            Self::Files => Panel::Sources,
            Self::Artifacts => Panel::Saved,
        }
    }

    const fn words(self) -> &'static str {
        match self {
            Self::Project => "Back to the project",
            Self::Files => "Back to files and notes",
            Self::Artifacts => "Back to the project’s artifacts",
        }
    }
}

#[derive(Default)]
pub(super) struct Reader {
    id: String,
    /// What was open when this was, for the way back.
    from: OpenedFrom,
    artifact: Option<String>,
    path: PathBuf,
    scope: Option<FileScope>,
    request: u64,
    page: SourcePage,
    folders: Vec<SourcePage>,
    result: Option<Result<Box<SourceView>, String>>,
    plain: bool,
    copied: bool,
}

impl Reader {
    /// What was open before, for one step back.
    pub(super) const fn back(&self) -> Panel {
        self.from.panel()
    }

    pub(super) fn clear(&mut self) {
        // Keep the counter across closes. A late response cannot fill a
        // reopened reader for the same item.
        *self = Self {
            request: self.request,
            ..Default::default()
        };
    }
}

impl ProjectsView {
    pub(crate) fn read_source(
        &mut self,
        project_id: &str,
        scope: FileScope,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        self.reader = Reader {
            id: project_id.to_owned(),
            from: OpenedFrom::of(self.panel),
            path: path.to_owned(),
            request: self.reader.request,
            scope: Some(scope),
            ..Default::default()
        };
        self.go(Panel::Reader, cx);
        self.arrive(project_id);
        self.read_page(SourcePage::Open, cx);
    }

    pub(crate) fn read_project_artifact(
        &mut self,
        project_id: &str,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        self.reader = Reader {
            id: project_id.to_owned(),
            request: self.reader.request + 1,
            from: OpenedFrom::of(self.panel),
            artifact: Some(id.to_owned()),
            ..Default::default()
        };
        self.go(Panel::Reader, cx);
        self.arrive(project_id);
        self.scroll.set_offset(gpui_kit::Point::default());
    }

    fn read_page(&mut self, page: SourcePage, cx: &mut Context<Self>) {
        self.scroll.set_offset(gpui_kit::Point::default());
        self.focus = PageFocus::Wanted;
        let reader = &mut self.reader;
        reader.request += 1;
        reader.page = page;
        reader.copied = false;
        reader.result = None;
        let command = ProjectCommand::ReadSource {
            id: reader.id.clone(),
            path: reader.path.clone(),
            request: reader.request,
            page: Box::new(reader.page.clone()),
        };
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_err()
        {
            reader.result = Some(Err("The reader is busy. Try again in a moment.".into()));
        }
        cx.notify();
    }

    pub(crate) fn reader_event(&mut self, event: &ProjectEvent, cx: &mut Context<Self>) {
        let reader = &mut self.reader;
        let Some(scope) = &reader.scope else { return };
        match event {
            ProjectEvent::SourceRead {
                id,
                path,
                request,
                result,
            } if self.panel == Panel::Reader
                && reader.id == *id
                && reader.path == *path
                && reader.request == *request
                && reader.result.is_none() =>
            {
                reader.result = Some(result.clone());
            }
            ProjectEvent::Changed(project)
                if reader.id == project.id
                    && (!project.is_active() || &project.file_scope() != scope) =>
            {
                reader.scope = None;
                reader.result = None;
            }
            ProjectEvent::Loaded(all)
                if !all
                    .iter()
                    .any(|p| p.id == reader.id && p.is_active() && &p.file_scope() == scope) =>
            {
                reader.scope = None;
                reader.result = None;
            }
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn reader_panel(&self, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let reader = &self.reader;
        let mut panel = v_flex()
            .id("project-reader")
            .test_support()
            .w_full()
            .max_w(t.chat.column_width)
            .min_w_0()
            .gap(t.space.medium);
        let from = reader.from;
        let head = |title: String, actions: Vec<AnyElement>, cx: &mut Context<Self>| {
            parts::panel_head(
                design::quiet_icon_button(
                    "project-reader-back",
                    IconName::ChevronLeft,
                    from.words(),
                    cx,
                )
                .on_click(cx.listener(move |view, _, _, cx| view.go(from.panel(), cx))),
                "project-reader-title",
                title,
                actions,
                cx,
            )
        };
        if let Some(id) = reader.artifact.as_ref() {
            let Some(shell) = self.shell.upgrade() else {
                return panel.into_any_element();
            };
            // Recheck the live relationship every frame so a removed link or
            // deleted item cannot leave a stale copy of the text on screen.
            let Some(artifact) = shell
                .read(cx)
                .state
                .artifacts
                .get(id)
                .filter(|a| reader.id == project.id && project.includes_artifact(a))
            else {
                return panel
                    .child(head("Not here any more".to_owned(), Vec::new(), cx))
                    .child(caption(
                        "project-reader-changed",
                        "This item is no longer in this project.",
                        cx,
                    ))
                    .into_any_element();
            };
            let title = artifact.title.clone();
            let content = artifact.content.clone();
            let id = id.clone();
            let manage = design::in_sight(
                design::calm_button("project-artifact-manage", "Open in Artifacts", cx)
                    .tooltip("Edit, organise or view previous versions")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let _ = view
                            .shell
                            .update(cx, |shell, cx| shell.open_artifact(&id, cx));
                    })),
            );
            return panel
                .child(head(title, vec![manage.into_any_element()], cx))
                .child(self.reader_text(&content, true, cx))
                .into_any_element();
        }
        let Some(source) = project.sources.iter().find(|s| {
            s.path == reader.path && s.on && project.id == reader.id && reader.scope.is_some()
        }) else {
            return panel
                .child(head("Changed since you opened it".to_owned(), Vec::new(), cx))
                .child(caption(
                    "project-reader-changed",
                    "What this project can read has changed, or this item is switched off. Check Files and notes and open it again.",
                    cx,
                ))
                .into_any_element();
        };
        panel = panel.child(head(source.label(), Vec::new(), cx));
        if source.kind == SourceKind::Folder && matches!(reader.page, SourcePage::Part { .. }) {
            panel = panel.child(
                h_flex().child(design::in_sight(
                    design::text_button("project-reader-files", "All files in this folder", cx)
                        .mx_0()
                        .on_click(cx.listener(|view, _, _, cx| {
                            let page = view.reader.folders.last().cloned().unwrap_or_default();
                            view.read_page(page, cx);
                        })),
                )),
            );
        }
        let content = match reader.result.as_ref() {
            None => caption("project-reader-loading", "Opening…", cx),
            Some(Err(message)) => parts::problem(
                "project-reader-problem",
                message.clone(),
                Some(
                    design::in_sight(
                        design::text_button("project-reader-retry", "Try again", cx)
                            .mx_0()
                            .on_click(cx.listener(|view, _, _, cx| {
                                // A rescan invalidates file versions and cursors.
                                view.reader.folders.clear();
                                view.read_page(SourcePage::Open, cx);
                            })),
                    )
                    .into_any_element(),
                ),
                cx,
            ),
            Some(Ok(result)) => match result.as_ref() {
                SourceView::Note(text) => self.reader_text(text, true, cx),
                SourceView::Folder(list) => self.reader_files(list, cx),
                SourceView::Part { passage, count } => {
                    let reference = passage.reference.clone();
                    let n = reference.ordinal;
                    let count = *count;
                    let mut controls = h_flex().w_full().flex_wrap().gap(t.space.small);
                    for (id, label, ordinal) in [
                        ("project-reader-prev", "Previous", n.checked_sub(1)),
                        (
                            "project-reader-next",
                            "Next",
                            n.checked_add(1).filter(|i| u64::from(*i) < count),
                        ),
                    ] {
                        // Both keep their place, so that a second press never does the other thing.
                        if count > 1 {
                            let page = SourcePage::Part {
                                reference: sovra_core::file_index::PassageRef {
                                    ordinal: ordinal.unwrap_or(n),
                                    ..reference.clone()
                                },
                                count,
                            };
                            controls = controls.child(design::in_sight(design::resting(
                                design::calm_button(id, label, cx).on_click(cx.listener(
                                    move |view, _, _, cx| view.read_page(page.clone(), cx),
                                )),
                                ordinal.is_none(),
                                cx,
                            )));
                        }
                    }
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(caption(
                            "project-reader-part",
                            format!(
                                "{} · Part {} of {count} · Lines {}–{}",
                                passage.path,
                                u64::from(n) + 1,
                                passage.start_line,
                                passage.end_line
                            ),
                            cx,
                        ))
                        .when_some(passage.note.as_ref(), |list, note| {
                            list.child(caption("project-reader-caveat", note.clone(), cx))
                        })
                        .child(controls)
                        .child(self.reader_text(
                            &passage.text,
                            passage.path.to_ascii_lowercase().ends_with(".md"),
                            cx,
                        ))
                        .into_any_element()
                }
            },
        };
        panel.child(content).into_any_element()
    }

    fn reader_text(&self, text: &str, formatted: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let words = SharedString::from(text.to_owned());
        let copy = words.clone();
        let copy_label = if self.reader.copied {
            "Copied"
        } else {
            "Copy text"
        };
        let plain = !formatted || self.reader.plain;
        v_flex()
            .id("project-reader-body")
            .test_support()
            .role(Role::Article)
            .aria_label(words.chars().take(320).collect::<String>())
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .when(formatted, |row| {
                        row.child(design::in_sight(
                            design::button(
                                "project-reader-format",
                                if plain { "Formatted" } else { "Plain text" },
                                cx,
                            )
                            .small()
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.reader.plain = !view.reader.plain;
                                cx.notify();
                            })),
                        ))
                    })
                    .child(design::in_sight(
                        design::button("project-reader-copy", copy_label, cx)
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                                view.reader.copied = true;
                                cx.notify();
                            })),
                    )),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .sovra_text(TextRole::Reading, cx)
                    .child(if plain {
                        div()
                            .id("project-reader-plain")
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .child(design::paragraph(words))
                            .into_any_element()
                    } else {
                        TextView::markdown(("project-reader-markdown", self.reader.request), words)
                            .w_full()
                            .min_w_0()
                            .style(design::markdown_style(cx))
                            .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
                            .on_link_click(|_, _, _, _| {})
                            .selectable(true)
                            .scrollable(false)
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn reader_files(
        &self,
        list: &sovra_core::file_index::CatalogPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut rows = v_flex().w_full().min_w_0().gap(t.space.hair);
        if list.files.is_empty() {
            rows = rows.child(caption("project-reader-empty", "No files to show here. If you just added this folder, wait for the scan to finish and reopen it.", cx));
        }
        for (index, file) in list.files.iter().enumerate() {
            let name = file.path.clone();
            if let Some(reference) = file.passage_at(0) {
                let page = SourcePage::Part {
                    reference,
                    count: file.passage_count,
                };
                // The end of a long path is what tells two files apart.
                let (folder, file) = name.rsplit_once('/').unwrap_or(("", &name));
                rows = rows.child(
                    parts::row(cx).child(design::in_sight(
                        parts::line(
                            ("project-reader-file", index),
                            format!("Read {name}"),
                            Line {
                                icon: IconName::FileText,
                                state: State::Fine,
                                name: file.to_owned().into(),
                                detail: folder.to_owned().into(),
                                told: None,
                            },
                            false,
                            cx,
                        )
                        .tooltip(name.clone())
                        .on_click(
                            cx.listener(move |view, _, _, cx| view.read_page(page.clone(), cx)),
                        ),
                    )),
                );
            } else {
                rows = rows.child(
                    div()
                        .id(("project-reader-unreadable", index))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(format!("{name} · No readable text"))
                        .min_w_0()
                        .w_full()
                        .p(t.space.small)
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(t.text_secondary)
                        .child(design::paragraph(format!("{name} · No readable text"))),
                );
            }
        }
        let first = self.reader.folders.is_empty();
        rows.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(t.space.small)
                // Both keep their place, so that a second press never does the other thing.
                .when(!first || list.next_cursor.is_some(), |row| {
                    let next = list.next_cursor.clone();
                    let last = next.is_none();
                    row.child(design::in_sight(design::resting(
                        design::calm_button("project-reader-previous-files", "Previous", cx)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.reader.folders.pop();
                                view.read_page(
                                    view.reader.folders.last().cloned().unwrap_or_default(),
                                    cx,
                                );
                            })),
                        first,
                        cx,
                    )))
                    .child(design::in_sight(design::resting(
                        design::calm_button("project-reader-more", "Next files", cx).on_click(
                            cx.listener(move |view, _, _, cx| {
                                let Some(cursor) = next.clone() else { return };
                                let page = SourcePage::More(cursor);
                                view.reader.folders.push(page.clone());
                                view.read_page(page, cx);
                            }),
                        ),
                        last,
                        cx,
                    )))
                }),
        )
        .into_any_element()
    }
}
