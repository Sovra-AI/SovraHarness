//! The files of a folder, or of all of them: found by name and by how much of
//! them could be read, a page at a time. One of them opens in their place.

use super::*;
use crate::projects_view::parts::{self, Line, Told};
use gpui_kit::{AnyElement, Role};
use sovra_core::file_index::{
    CatalogCursor, CatalogEntry, CatalogFilter, CatalogPage, CatalogQuery, ExtractionState,
};

mod preview;

pub(super) struct BrowserView {
    open: bool,
    root: Option<String>,
    name: Entity<InputState>,
    extraction: Option<ExtractionState>,
    match_case: bool,
    cursors: Vec<Option<CatalogCursor>>,
    selected: Option<CatalogEntry>,
    /// How far down the page was when a file was opened from it.
    files_at: gpui_kit::Point<gpui_kit::Pixels>,
    preview_scroll: gpui_kit::ScrollHandle,
    version_scroll: gpui_kit::ScrollHandle,
    _input: gpui_kit::Subscription,
}

impl BrowserView {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Part of a file’s name"));
        let subscription =
            cx.subscribe_in(
                &name,
                window,
                |shell, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } => shell.reload_index_inventory(cx),
                    InputEvent::Change => shell.index_name_changed(cx),
                    _ => {}
                },
            );
        Self {
            open: false,
            root: None,
            name,
            extraction: None,
            match_case: false,
            cursors: vec![None],
            selected: None,
            files_at: gpui_kit::Point::default(),
            preview_scroll: gpui_kit::ScrollHandle::new(),
            version_scroll: gpui_kit::ScrollHandle::new(),
            _input: subscription,
        }
    }

    /// The folder whose files show; `None` for the files of every folder.
    pub(super) fn root(&self) -> Option<&str> {
        self.root.as_deref()
    }

    /// The folder that was open is not used any more.
    pub(super) fn forget_missing(&mut self, roots: &[IndexedRoot]) {
        let gone = match &self.root {
            Some(id) => !roots.iter().any(|root| root.id == *id),
            None => roots.is_empty(),
        };
        if gone {
            self.open = false;
            self.root = None;
            self.selected = None;
        }
    }
}

pub(super) fn is_open(shell: &Shell) -> bool {
    shell.file_index.browser.open
}

/// The file that is open. Its folder may have changed since, and then nothing
/// of it is shown any more.
pub(super) fn selected(shell: &Shell) -> Option<&CatalogEntry> {
    shell
        .file_index
        .browser
        .selected
        .as_ref()
        .filter(|_| shell.file_index.state.browser.page.is_some())
}

pub(super) fn close(shell: &mut Shell) {
    shell.file_index.browser.open = false;
    shell.file_index.browser.selected = None;
    shell.file_index.state.browser.invalidate();
    shell.file_index.state.versions.close();
}

/// The press that leaves the folder, or the files of every folder.
pub(super) fn leave(narrow: bool, cx: &mut Context<Shell>) -> gpui_kit::component::button::Button {
    bits::leave("close-index-inventory", narrow, cx).on_click(cx.listener(|shell, _, _, cx| {
        close(shell);
        opened::leave(shell);
        cx.notify();
    }))
}

impl Shell {
    /// Opens one folder, or the files of every folder.
    pub(crate) fn browse_index_folder(
        &mut self,
        root: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.browse_index_named(root, "", window, cx);
    }

    /// Opens a folder at one file: its name stands in the box already, and
    /// clearing the box shows the whole folder. In a folder that is gone or was
    /// never read there is nothing to find, so it opens as it always does.
    pub(crate) fn browse_index_file(
        &mut self,
        root: String,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = self.file_index.state.roots.iter().any(|known| {
            known.id == root
                && (known.completed_at.is_some() || known.status != IndexStatus::Pending)
        });
        // Only the name itself is looked for, never the folders it lies in.
        let name = if read { words::file_name(name) } else { "" };
        self.browse_index_named(Some(root), name, window, cx);
    }

    fn browse_index_named(
        &mut self,
        root: Option<String>,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = name.to_owned();
        opened::arrive(self);
        report::close(self);
        self.file_index.answers.close();
        self.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
        self.file_index.removing = None;
        self.file_index.semantic_root = None;
        self.file_index.browser.open = true;
        self.file_index.browser.root = root;
        self.file_index.browser.extraction = None;
        self.file_index.browser.match_case = false;
        self.file_index
            .browser
            .name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.reload_index_inventory(cx);
    }

    /// An emptied box shows all the files again. Anything else waits for
    /// **Find**, which is what the button beside the box says from now on.
    fn index_name_changed(&mut self, cx: &mut Context<Self>) {
        let empty = self
            .file_index
            .browser
            .name
            .read(cx)
            .value()
            .trim()
            .is_empty();
        let named = self
            .file_index
            .state
            .browser
            .query
            .filter
            .name_contains
            .is_some();
        if empty && named && is_open(self) {
            self.reload_index_inventory(cx);
        }
        cx.notify();
    }

    fn reload_index_inventory(&mut self, cx: &mut Context<Self>) {
        self.file_index.state.versions.close();
        let view = &mut self.file_index.browser;
        view.cursors = vec![None];
        view.selected = None;
        if view
            .root
            .as_ref()
            .is_some_and(|id| !self.file_index.state.roots.iter().any(|r| r.id == *id))
        {
            view.root = None;
        }
        let name = view.name.read(cx).value().trim().to_owned();
        let query = CatalogQuery {
            filter: CatalogFilter {
                roots: view.root.clone().into_iter().collect(),
                name_contains: (!name.is_empty()).then_some(name),
                match_case: view.match_case,
                extraction: view.extraction,
                ..CatalogFilter::default()
            },
            ..CatalogQuery::default()
        };
        let command = self.file_index.state.browser.browse(query);
        self.index_command(command, cx);
    }

    fn inventory_page(&mut self, next: bool, cx: &mut Context<Self>) {
        let state = &mut self.file_index.state.browser;
        if state.loading {
            return;
        }
        let view = &mut self.file_index.browser;
        if next {
            let Some(cursor) = state
                .page
                .as_ref()
                .and_then(|page| page.next_cursor.clone())
            else {
                return;
            };
            view.cursors.push(Some(cursor));
        } else if view.cursors.len() > 1 {
            view.cursors.pop();
        } else {
            return;
        }
        view.selected = None;
        let mut query = state.query.clone();
        query.cursor = view.cursors.last().cloned().flatten();
        let command = state.browse(query);
        self.index_command(command, cx);
    }

    fn inspect_index_file(&mut self, entry: CatalogEntry, cx: &mut Context<Self>) {
        self.file_index.state.browser.close_preview();
        self.file_index.state.versions.close();
        self.file_index.browser.files_at = self.knowledge_scroll.offset();
        self.back_to_top_of(crate::knowledge_view::KnowledgePlace::Folders);
        self.file_index
            .browser
            .preview_scroll
            .set_offset(gpui_kit::Point::default());
        if let Some(reference) = entry.first_passage.clone() {
            let command = self.file_index.state.browser.preview(reference);
            self.index_command(command, cx);
        }
        self.file_index.browser.selected = Some(entry);
        cx.notify();
    }

    fn close_index_file(&mut self, cx: &mut Context<Self>) {
        self.file_index.browser.selected = None;
        self.file_index.state.browser.close_preview();
        self.file_index.state.versions.close();
        // The files are where they were left.
        self.knowledge_scroll
            .set_offset(self.file_index.browser.files_at);
        cx.notify();
    }

    fn preview_index_part(&mut self, ordinal: u32, cx: &mut Context<Self>) {
        if self.file_index.state.browser.previewing {
            return;
        }
        let Some(reference) = self
            .file_index
            .browser
            .selected
            .as_ref()
            .and_then(|entry| entry.passage_at(ordinal))
        else {
            return;
        };
        self.file_index
            .browser
            .preview_scroll
            .set_offset(gpui_kit::Point::default());
        let command = self.file_index.state.browser.preview(reference);
        self.index_command(command, cx);
    }
}

/// How much of a file could be read, as something to choose from.
const KINDS: [(&str, &str, Option<ExtractionState>); 5] = [
    ("inventory-all", "All", None),
    ("inventory-text", "Read", Some(ExtractionState::Text)),
    (
        "inventory-partial",
        "Partly read",
        Some(ExtractionState::PartialText),
    ),
    (
        "inventory-metadata",
        "Only the name",
        Some(ExtractionState::MetadataOnly),
    ),
    (
        "inventory-failed",
        "Could not be read",
        Some(ExtractionState::Failed),
    ),
];

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let panel = v_flex()
        .id("index-inventory")
        .test_support()
        .role(Role::Group)
        .aria_label("Files")
        .w_full()
        .min_w_0()
        .gap(t.space.small);
    if let Some(entry) = selected(shell) {
        return panel
            .child(preview::render(shell, entry, cx))
            .into_any_element();
    }
    let state = &shell.file_index.state.browser;
    let panel = panel
        .child(parts::section_title("index-inventory-title", "Files", cx))
        .child(find(shell, cx))
        .child(
            bits::presses(cx).children(KINDS.map(|(id, label, extraction)| {
                design::in_sight(
                    bits::choice(
                        id,
                        label,
                        shell.file_index.browser.extraction == extraction,
                        cx,
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.file_index.browser.extraction = extraction;
                        shell.reload_index_inventory(cx);
                    })),
                )
            })),
        )
        .children(
            state
                .loading
                .then(|| bits::progress("index-inventory-loading", "Getting the files…", cx)),
        )
        .children(state.error.clone().map(|error| {
            parts::problem(
                "index-inventory-problem",
                format!("The files cannot be shown now. {error}"),
                Some(
                    design::in_sight(
                        design::calm_button("index-inventory-retry", "Try again", cx).on_click(
                            cx.listener(|shell, _, _, cx| shell.reload_index_inventory(cx)),
                        ),
                    )
                    .into_any_element(),
                ),
                cx,
            )
        }));
    match &state.page {
        Some(page) => panel.child(files(shell, page, cx)).into_any_element(),
        None => panel.into_any_element(),
    }
}

/// The box for a name, and what goes with it.
fn find(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let view = &shell.file_index.browser;
    let typed = view.name.read(cx).value().trim().to_owned();
    let asked = shell
        .file_index
        .state
        .browser
        .query
        .filter
        .name_contains
        .clone()
        .unwrap_or_default();
    // With nothing new in the box the same press looks again.
    let (words, spoken) = if typed == asked {
        ("Reload", "Reload the files")
    } else {
        ("Find", "Find files by name")
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            bits::presses(cx)
                .child(
                    div().flex_1().min_w(t.board.name_least).child(
                        Input::new(&view.name)
                            .id("index-inventory-name")
                            .cleanable(true)
                            .aria_label("Find files by name"),
                    ),
                )
                .child(design::in_sight(
                    design::calm_button("reload-index-inventory", words, cx)
                        .accessibility_label(spoken)
                        .on_click(cx.listener(|shell, _, _, cx| shell.reload_index_inventory(cx))),
                )),
        )
        .children((!typed.is_empty() || view.match_case).then(|| {
            Checkbox::new("inventory-match-case")
                .cursor_pointer()
                .max_w_full()
                .label("Capital letters have to match")
                .checked(view.match_case)
                .on_click(cx.listener(|shell, checked, _, cx| {
                    shell.file_index.browser.match_case = *checked;
                    shell.reload_index_inventory(cx);
                }))
        }))
}

/// Why files can be missing although nothing hides them.
fn unfinished(page: &CatalogPage) -> Option<&'static str> {
    let any = |wanted: &[IndexStatus]| {
        page.coverage
            .iter()
            .any(|scope| wanted.contains(&scope.status))
    };
    if any(&[IndexStatus::Pending, IndexStatus::Scanning]) {
        Some("Reading is not finished, so files can be missing here. Press Reload to look again.")
    } else if any(&[
        IndexStatus::Cancelled,
        IndexStatus::Interrupted,
        IndexStatus::Failed,
    ]) {
        // Looking again shows no more of them.
        Some(
            "Reading did not get to the end, so files can be missing here. Read the folder again to find them.",
        )
    } else {
        None
    }
}

/// An empty list: what was looked for, each choice that can hide a file, and
/// the press that takes that choice back.
fn nothing_shows(
    shell: &Shell,
    unfinished: Option<&'static str>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let filter = &shell.file_index.state.browser.query.filter;
    let kind = KINDS
        .iter()
        .find(|(_, _, extraction)| extraction.is_some() && *extraction == filter.extraction)
        .map(|(_, label, _)| *label);
    let capitals = filter.match_case && filter.name_contains.is_some();
    let mut said = vec![match (&filter.name_contains, kind) {
        (Some(name), Some(kind)) => {
            format!("No file under “{kind}” has “{name}” in its name.")
        }
        (Some(name), None) => format!("No file here has “{name}” in its name."),
        (None, Some(kind)) => format!("There are no files under “{kind}”."),
        (None, None) if unfinished.is_some() => "There are no files to show yet.".into(),
        (None, None) => "There are no files here that Sovra can show. Add some to the folder on your computer, and they appear here.".into(),
    }];
    if capitals {
        said.push("Capital letters have to match.".into());
    }
    said.extend(unfinished.map(str::to_owned));
    if filter.name_contains.is_some() && kind.is_none() && !capitals && unfinished.is_none() {
        said.push("Try a shorter part of it.".into());
    }
    let every_kind = kind.map(|_| {
        design::in_sight(
            design::calm_button("inventory-show-every-kind", "Look at all files", cx).on_click(
                cx.listener(|shell, _, _, cx| {
                    shell.file_index.browser.extraction = None;
                    shell.reload_index_inventory(cx);
                }),
            ),
        )
    });
    let any_capitals = capitals.then(|| {
        design::in_sight(
            design::calm_button("inventory-ignore-case", "Ignore capital letters", cx).on_click(
                cx.listener(|shell, _, _, cx| {
                    shell.file_index.browser.match_case = false;
                    shell.reload_index_inventory(cx);
                }),
            ),
        )
    });
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(bits::progress("index-inventory-empty", said.join(" "), cx))
        .children((every_kind.is_some() || any_capitals.is_some()).then(|| {
            bits::presses(cx)
                .children(every_kind)
                .children(any_capitals)
        }))
        .into_any_element()
}

fn files(shell: &Shell, page: &CatalogPage, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let view = &shell.file_index.browser;
    let loading = shell.file_index.state.browser.loading;
    let unfinished = unfinished(page);
    let list = v_flex().w_full().min_w_0().gap(t.space.hair);
    if page.files.is_empty() {
        return nothing_shows(shell, unfinished, cx);
    }
    let pages = view.cursors.len() > 1 || page.next_cursor.is_some();
    let mut count = words::files(page.total_files);
    if pages {
        count = format!("{count}. Page {}", view.cursors.len());
    }
    let every = view.root.is_none();
    list.child(bits::progress("index-inventory-count", count, cx))
        .children(unfinished.map(|why| bits::note("index-inventory-reading", why, Role::Note, cx)))
        .children(
            page.files
                .iter()
                .enumerate()
                .map(|(index, entry)| file_line(index, entry, every, cx)),
        )
        .children(pages.then(|| {
            bits::presses(cx)
                .pt(t.space.small)
                .child(design::in_sight(
                    design::resting(
                        design::calm_button("inventory-previous", "Previous page", cx),
                        view.cursors.len() <= 1 || loading,
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, _, cx| shell.inventory_page(false, cx))),
                ))
                .child(design::in_sight(
                    design::resting(
                        design::calm_button("inventory-next", "Next page", cx),
                        page.next_cursor.is_none() || loading,
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, _, cx| shell.inventory_page(true, cx))),
                ))
        }))
        .into_any_element()
}

/// One file. Among the files of every folder it also says which folder it is in.
fn file_line(
    index: usize,
    entry: &CatalogEntry,
    every: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let name = words::file_name(&entry.path).to_owned();
    let what = words::file_line(entry);
    let folder = every.then(|| words::folder_name(std::path::Path::new(&entry.root_path)));
    let place = [folder.unwrap_or_default(), words::file_place(&entry.path)]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" › ");
    let (detail, spoken) = if place.is_empty() {
        (what.clone(), format!("{name}. {what}"))
    } else {
        (
            format!("{what} · {place}"),
            format!("{name}, in {place}. {what}"),
        )
    };
    let opened = entry.clone();
    let line = parts::line(
        ("inspect-index-file", index),
        spoken,
        Line {
            icon: words::file_icon(entry),
            state: if entry.extraction == ExtractionState::Failed {
                parts::State::Failed
            } else {
                parts::State::Fine
            },
            name: name.into(),
            detail: detail.into(),
            // The whole of where it is, also where there is no room to show it.
            told: Some(Told {
                id: ("index-inventory-path", index).into(),
                role: Role::Note,
                words: entry.path.clone().into(),
            }),
        },
        false,
        cx,
    )
    .on_click(cx.listener(move |shell, _, _, cx| {
        shell.inspect_index_file(opened.clone(), cx);
    }));
    div()
        .id(("index-inventory-row", index))
        .test_support()
        .w_full()
        .min_w_0()
        .child(parts::row(cx).child(design::in_sight(line)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Page, click_control as click, told};
    use super::*;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px, size};
    use sovra_core::{
        Event,
        file_index::{
            FileVersion, HistoryPassageRef, IndexEvent, IndexPassage, IndexProgress, PassageRef,
            ScanOptions, VersionPage,
        },
        models::InterfaceScale,
    };
    use sovra_runtime::Client;

    fn root() -> IndexedRoot {
        IndexedRoot {
            id: "r".into(),
            path: "/chosen".into(),
            status: IndexStatus::Ready,
            progress: IndexProgress::default(),
            issues: vec![],
            completed_at: Some(1),
            auto_refresh: false,
            scan_options: ScanOptions::default(),
            train_ok: false,
        }
    }

    fn page() -> CatalogPage {
        CatalogPage {
            revision: 1,
            total_files: 41,
            total_known_bytes: 200,
            unknown_sizes: 0,
            coverage: vec![(&root()).into()],
            groups: vec![],
            has_more: true,
            next_cursor: Some(CatalogCursor {
                revision: 1,
                filter_key: "k".into(),
                root_id: "r".into(),
                path: "notes.txt".into(),
                file_id: "f".into(),
            }),
            files: vec![CatalogEntry {
                root_id: "r".into(),
                root_path: "/chosen".into(),
                file_id: "f".into(),
                path: format!("{}/notes.txt", "longdirectory".repeat(40)),
                byte_size: Some(200),
                mime_type: Some("text/plain".into()),
                content_digest: None,
                observed_at: Some(1),
                modified_at: None,
                created_at: None,
                extraction: ExtractionState::PartialText,
                note: Some("Some content was not read. The second slide could not be decoded; check the original presentation.".into()),
                passage_count: 3,
                first_passage: Some(PassageRef {
                    root_id: "r".into(),
                    file_id: "f".into(),
                    version_id: "v".into(),
                    ordinal: 0,
                }),
            }],
        }
    }

    fn passage() -> IndexPassage {
        IndexPassage {
            reference: page().files[0].first_passage.clone().unwrap(),
            path: "notes.txt".into(),
            text: format!(
                "<script>never execute</script>\n{}",
                "long source line ".repeat(600)
            ),
            start_line: 1,
            end_line: 2,
            mime_type: "text/plain".into(),
            note: None,
            observed_at: 1,
            modified_at: None,
        }
    }

    #[gpui_kit::test]
    fn inventory_buttons_page_filter_and_preview_through_client(cx: &mut TestAppContext) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        events
            .send_blocking(Event::FileIndex(IndexEvent::Roots(vec![root()])))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.select_tab(NavTab::Knowledge, cx);
                shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
            });
            click(window, cx, "browse-all-indexed-files");
        })
        .unwrap();
        let (request_id, query) = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| {
                if let Command::FileIndex(IndexCommand::Browse { request_id, query }) = command {
                    Some((request_id, query))
                } else {
                    None
                }
            })
            .unwrap();
        assert!(query.filter.roots.is_empty() && query.cursor.is_none());
        assert!(!query.filter.match_case);
        events
            .send_blocking(Event::FileIndex(IndexEvent::Browsed {
                request_id,
                result: Ok(page()),
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            click(window, cx, ("inspect-index-file", 0usize));
        })
        .unwrap();
        let (preview_id, reference) = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| {
                if let Command::FileIndex(IndexCommand::Preview {
                    request_id,
                    reference,
                }) = command
                {
                    Some((request_id, reference))
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(reference, passage().reference);
        events
            .send_blocking(Event::FileIndex(IndexEvent::Previewed {
                request_id: preview_id,
                result: Ok(passage()),
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("index-details-r").is_none());
            assert!(
                window.try_find("index-preview-next").is_some(),
                "Saved text must be navigable beyond its first part"
            );
            window.click("knowledge-overview", cx);
            window.render_frame(cx);
            assert!(window.try_find("index-inventory").is_none());
            click(window, cx, "knowledge-files");
            window.render_frame(cx);
            assert_eq!(
                shell
                    .read(cx)
                    .file_index
                    .state
                    .browser
                    .preview
                    .as_ref()
                    .unwrap()
                    .text,
                passage().text
            );
        })
        .unwrap();
        for (control, ordinal) in [
            ("index-preview-next", 1),
            ("index-preview-last", 2),
            ("index-preview-previous", 1),
            ("index-preview-first", 0),
        ] {
            cx.update_window(window.into(), |_, window, cx| {
                click(window, cx, control);
                window.render_frame(cx);
                assert_eq!(window.find("index-preview-next").disabled(), Some(true));
            })
            .unwrap();
            let (mut request_id, reference) = std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|command| match command {
                    Command::FileIndex(IndexCommand::Preview {
                        request_id,
                        reference,
                    }) => Some((request_id, reference)),
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                reference,
                PassageRef {
                    ordinal,
                    ..passage().reference
                }
            );
            if ordinal == 2 {
                events
                    .send_blocking(Event::FileIndex(IndexEvent::Previewed {
                        request_id,
                        result: Err(IndexError("Reader is busy".into())),
                    }))
                    .unwrap();
                cx.run_until_parked();
                cx.update_window(window.into(), |_, window, cx| {
                    click(window, cx, "index-preview-retry");
                })
                .unwrap();
                let retry = std::iter::from_fn(|| commands.try_recv().ok())
                    .find_map(|command| match command {
                        Command::FileIndex(IndexCommand::Preview {
                            request_id,
                            reference,
                        }) => Some((request_id, reference)),
                        _ => None,
                    })
                    .unwrap();
                assert!(retry.0 > request_id);
                assert_eq!(retry.1, reference);
                request_id = retry.0;
            }
            let current = IndexPassage {
                reference,
                text: format!("Saved source part {ordinal}"),
                ..passage()
            };
            events
                .send_blocking(Event::FileIndex(IndexEvent::Previewed {
                    request_id,
                    result: Ok(current.clone()),
                }))
                .unwrap();
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(
                    shell.read(cx).file_index.state.browser.preview.as_ref(),
                    Some(&current)
                );
                let position = format!("Part {} of 3", ordinal + 1);
                assert_eq!(
                    window.find("index-preview-position").label(),
                    Some(position.as_str())
                );
                assert_eq!(
                    window.find("index-preview-next").disabled() == Some(true),
                    ordinal == 2
                );
                assert_eq!(
                    window.find("index-preview-previous").disabled() == Some(true),
                    ordinal == 0
                );
            })
            .unwrap();
        }
        cx.update_window(window.into(), |_, window, cx| {
            click(window, cx, "close-index-preview");
            click(window, cx, "inventory-next");
        })
        .unwrap();
        let (request_id, query) = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| {
                if let Command::FileIndex(IndexCommand::Browse { request_id, query }) = command {
                    Some((request_id, query))
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(query.cursor, page().next_cursor);
        events
            .send_blocking(Event::FileIndex(IndexEvent::Browsed {
                request_id,
                result: Ok(page()),
            }))
            .unwrap();
        cx.run_until_parked();
        for (id, extraction) in [
            ("inventory-partial", ExtractionState::PartialText),
            ("inventory-failed", ExtractionState::Failed),
        ] {
            cx.update_window(window.into(), |_, window, cx| {
                click(window, cx, id);
            })
            .unwrap();
            let query = std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|command| {
                    if let Command::FileIndex(IndexCommand::Browse { query, .. }) = command {
                        Some(query)
                    } else {
                        None
                    }
                })
                .unwrap();
            assert_eq!(query.filter.extraction, Some(extraction));
            assert_eq!(query.cursor, None);
        }
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell
                    .file_index
                    .browser
                    .name
                    .update(cx, |input, cx| input.set_value("Notes", window, cx));
                cx.notify();
            });
            click(window, cx, "inventory-match-case");
        })
        .unwrap();
        let query = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                Command::FileIndex(IndexCommand::Browse { query, .. }) => Some(query),
                _ => None,
            })
            .unwrap();
        assert!(query.filter.match_case && query.cursor.is_none());
        assert_eq!(query.filter.name_contains.as_deref(), Some("Notes"));
        assert_eq!(query.filter.extraction, Some(ExtractionState::Failed));
        cx.update_window(window.into(), |_, _, cx| {
            assert!(shell.read(cx).file_index.state.browser.preview.is_none());
            assert_eq!(shell.read(cx).file_index.browser.cursors.len(), 1);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn inventory_and_literal_preview_fit_minimum_wide_and_double_text_in_both_themes(
        cx: &mut TestAppContext,
    ) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                shell.update(cx, |shell, cx| {
                    shell.file_index.apply(&IndexEvent::Roots(vec![root()]));
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
                    shell.browse_index_folder(None, window, cx);
                    shell.file_index.state.browser.page = Some(page());
                    shell.file_index.state.browser.loading = false;
                    shell.file_index.browser.match_case = true;
                });
                let files = [
                    "index-inventory",
                    "close-index-inventory",
                    "reload-index-inventory",
                    "inventory-match-case",
                    "inventory-metadata",
                    "inventory-failed",
                    "inventory-partial",
                    "index-inventory-count",
                    "inventory-next",
                ];
                let file = [
                    "index-inventory",
                    "close-index-preview",
                    "index-file-details",
                    "index-file-place",
                    "index-file-note",
                    "index-preview-text",
                    "index-preview-position",
                    "index-preview-first",
                    "index-preview-previous",
                    "index-preview-next",
                    "index-preview-last",
                    "save-shown-answer",
                    "index-versions",
                ];
                for (open, ids) in [(false, files.as_slice()), (true, file.as_slice())] {
                    shell.update(cx, |shell, cx| {
                        if open {
                            let state = &mut shell.file_index.state.browser;
                            state.preview_reference = Some(passage().reference);
                            state.preview = Some(passage());
                            shell.file_index.browser.selected = Some(page().files[0].clone());
                        }
                        cx.notify();
                    });
                    for mode in [ThemeMode::Dark, ThemeMode::Light] {
                        Theme::change(mode, Some(window), cx);
                        window.render_frame(cx);
                        window.render_frame(cx);
                        for id in ids {
                            let bounds = window.find(*id).bounds();
                            assert!(
                                bounds.left() >= px(0.) && bounds.right() <= px(width),
                                "{id} at {scale}%: {bounds:?}"
                            );
                            assert!(bounds.size.height > px(0.), "{id}: {bounds:?}");
                        }
                    }
                }
            })
            .unwrap();
        }
    }

    fn asked_for_files(shown: &Page) -> u64 {
        shown
            .asked()
            .into_iter()
            .find_map(|command| match command {
                IndexCommand::Browse { request_id, .. } => Some(request_id),
                _ => None,
            })
            .expect("the files are asked for")
    }

    #[gpui_kit::test]
    fn the_files_say_that_they_load_why_they_failed_and_that_there_are_none(
        cx: &mut TestAppContext,
    ) {
        let shown = Page::open(vec![root()], (640., 420.), 100, cx);
        shown.press("browse-index-r", cx);
        let request_id = asked_for_files(&shown);
        shown.see(cx, |window| {
            assert_eq!(
                told(window, "index-inventory-loading"),
                (Role::Status, "Getting the files…".into())
            );
        });
        shown.tell(
            IndexEvent::Browsed {
                request_id,
                result: Err(IndexError("The disk is busy.".into())),
            },
            cx,
        );
        shown.see(cx, |window| {
            assert!(window.try_find("index-inventory-loading").is_none());
            let (role, words) = told(window, "index-inventory-problem");
            assert_eq!(role, Role::Alert);
            assert!(
                words.starts_with("The files cannot be shown now. The disk is busy."),
                "{words}"
            );
        });
        shown.press("index-inventory-retry", cx);
        let request_id = asked_for_files(&shown);
        shown.tell(
            IndexEvent::Browsed {
                request_id,
                result: Ok(CatalogPage {
                    total_files: 0,
                    files: vec![],
                    next_cursor: None,
                    has_more: false,
                    ..page()
                }),
            },
            cx,
        );
        shown.see(cx, |window| {
            assert!(window.try_find("index-inventory-problem").is_none());
            let (role, words) = told(window, "index-inventory-empty");
            assert_eq!(role, Role::Status);
            assert!(words.starts_with("There are no files here"), "{words}");
        });
    }

    /// Opens the one file of the folder, with its first part read.
    fn open_file(shown: &Page, cx: &mut TestAppContext) {
        shown.press("browse-index-r", cx);
        let request_id = asked_for_files(shown);
        shown.tell(
            IndexEvent::Browsed {
                request_id,
                result: Ok(page()),
            },
            cx,
        );
        shown.press(("inspect-index-file", 0usize), cx);
        let request_id = shown
            .asked()
            .into_iter()
            .find_map(|command| match command {
                IndexCommand::Preview { request_id, .. } => Some(request_id),
                _ => None,
            })
            .expect("the words are asked for");
        shown.see(cx, |window| {
            assert_eq!(
                told(window, "index-preview-loading"),
                (Role::Status, "Getting the words…".into())
            );
        });
        shown.tell(
            IndexEvent::Previewed {
                request_id,
                result: Ok(passage()),
            },
            cx,
        );
    }

    #[gpui_kit::test]
    fn a_part_of_a_file_is_saved_as_an_answer_and_the_way_back_leads_to_the_files(
        cx: &mut TestAppContext,
    ) {
        let shown = Page::open(vec![root()], (640., 420.), 100, cx);
        open_file(&shown, cx);
        shown.press("save-shown-answer", cx);
        assert!(
            shown
                .asked()
                .contains(&IndexCommand::SaveAnswer(passage().reference))
        );
        shown.see(cx, |window| {
            for (id, label) in [
                ("index-preview-first", "First part"),
                ("index-preview-previous", "Previous part"),
                ("index-preview-next", "Next part"),
                ("index-preview-last", "Last part"),
                ("close-index-preview", "Back to the files"),
            ] {
                assert_eq!(told(window, id).1, label);
            }
        });
        shown.press("close-index-preview", cx);
        shown.see(cx, |window| {
            assert!(window.try_find("index-file-details").is_none());
            assert!(window.try_find(("inspect-index-file", 0usize)).is_some());
            assert!(window.try_find("index-open-folder").is_some());
        });
    }

    #[gpui_kit::test]
    fn the_words_of_another_file_are_never_shown_as_those_of_the_open_one(cx: &mut TestAppContext) {
        let shown = Page::open(vec![root()], (640., 420.), 100, cx);
        open_file(&shown, cx);
        shown.change(cx, |shell, _, _| {
            let other = PassageRef {
                file_id: "other".into(),
                ..passage().reference
            };
            shell.file_index.state.browser.preview_reference = Some(other);
        });
        shown.see(cx, |window| {
            assert!(window.try_find("index-preview-text").is_none());
            assert_eq!(told(window, "index-preview-problem").0, Role::Alert);
        });
        shown.press("index-preview-retry", cx);
        assert!(shown.asked().iter().any(|command| matches!(
            command,
            IndexCommand::Preview { reference, .. } if *reference == passage().reference
        )));
    }

    fn version(read_on: u64) -> FileVersion {
        FileVersion {
            read_on,
            byte_size: Some(2048),
            modified_at: None,
            extraction: ExtractionState::Text,
            present: true,
            contents: Some(format!("contents {read_on}")),
            parts: 2,
            first: Some(HistoryPassageRef {
                root_id: "r".into(),
                file_id: "f".into(),
                observation: read_on,
                ordinal: 0,
            }),
        }
    }

    #[gpui_kit::test]
    fn a_file_shows_what_it_said_before(cx: &mut TestAppContext) {
        let shown = Page::open(vec![root()], (640., 420.), 100, cx);
        open_file(&shown, cx);
        let asked = || {
            shown
                .asked()
                .into_iter()
                .find_map(|command| match command {
                    IndexCommand::FileVersions { request_id, query } => {
                        assert_eq!(query.file_id.as_deref(), Some("f"));
                        Some(request_id)
                    }
                    _ => None,
                })
                .expect("the earlier versions are asked for")
        };
        shown.press("index-versions", cx);
        let request_id = asked();
        shown.see(cx, |window| {
            assert_eq!(told(window, "index-versions-loading").0, Role::Status);
        });
        shown.tell(
            IndexEvent::FileVersions {
                request_id,
                result: Err(IndexError("The disk is busy.".into())),
            },
            cx,
        );
        shown.see(cx, |window| {
            assert_eq!(told(window, "index-versions-problem").0, Role::Alert);
        });
        shown.press("index-versions-retry", cx);
        let request_id = asked();
        shown.tell(
            IndexEvent::FileVersions {
                request_id,
                result: Ok(VersionPage {
                    file_id: "f".into(),
                    versions: vec![version(1_700_000_000), version(1_600_000_000)],
                    next_before: None,
                }),
            },
            cx,
        );
        shown.see(cx, |window| {
            assert!(
                window.try_find(("index-version", 0usize)).is_none(),
                "the newest one stands above already"
            );
            assert_eq!(
                told(window, ("index-version", 1usize)).1,
                "Read on 13 September 2020 · 2 KB"
            );
        });
        shown.press(("index-version", 1usize), cx);
        let (request_id, reference) = shown
            .asked()
            .into_iter()
            .find_map(|command| match command {
                IndexCommand::ReadVersion {
                    request_id,
                    reference,
                } => Some((request_id, reference)),
                _ => None,
            })
            .expect("the words of that version are asked for");
        assert_eq!(Some(&reference), version(1_600_000_000).first.as_ref());
        shown.tell(
            IndexEvent::VersionRead {
                request_id,
                result: Ok((
                    reference.clone(),
                    IndexPassage {
                        text: "The meeting was on Tuesday.".into(),
                        ..passage()
                    },
                )),
            },
            cx,
        );
        shown.see(cx, |window| {
            assert_eq!(
                told(window, "index-version-text").1,
                "The meeting was on Tuesday."
            );
            assert_eq!(told(window, "index-version-position").1, "Part 1 of 2");
        });
        shown.press("index-version-next", cx);
        assert!(shown.asked().iter().any(|command| matches!(
            command,
            IndexCommand::ReadVersion { reference: next, .. }
                if next.ordinal == 1 && next.observation == reference.observation
        )));
    }

    /// The first request for files since the last look, with its filter.
    fn first_filter(shown: &Page) -> CatalogFilter {
        shown
            .asked()
            .into_iter()
            .find_map(|command| match command {
                IndexCommand::Browse { query, .. } => Some(query.filter),
                _ => None,
            })
            .expect("the files are asked for")
    }

    #[gpui_kit::test]
    fn a_folder_opens_at_one_file_and_an_emptied_box_shows_all_of_it(cx: &mut TestAppContext) {
        let shown = Page::open(vec![root()], (1280., 1000.), 100, cx);
        shown.asked();
        shown.change(cx, |shell, window, cx| {
            shell.browse_index_file("r".into(), "Letters/Plan (2).pdf", window, cx);
        });
        let asked = first_filter(&shown);
        assert_eq!(asked.name_contains.as_deref(), Some("Plan (2).pdf"));
        assert_eq!(asked.roots, ["r"]);
        shown.see(cx, |window| {
            assert!(window.try_find("index-open-folder").is_some());
        });
        // Emptied by the person, which the box reports; set by Sovra it does not.
        shown.change(cx, |shell, window, cx| {
            shell.file_index.browser.name.update(cx, |input, cx| {
                input.set_value("", window, cx);
                cx.emit(InputEvent::Change);
            });
        });
        let asked = first_filter(&shown);
        assert_eq!(asked.name_contains, None);
        assert_eq!(asked.roots, ["r"]);
    }

    #[gpui_kit::test]
    fn a_folder_that_is_gone_or_was_never_read_opens_without_a_name(cx: &mut TestAppContext) {
        let mut waiting = root();
        waiting.completed_at = None;
        waiting.status = IndexStatus::Pending;
        let shown = Page::open(vec![waiting], (1280., 1000.), 100, cx);
        for (id, roots) in [("r", vec!["r".to_owned()]), ("gone", vec![])] {
            shown.asked();
            shown.change(cx, |shell, window, cx| {
                shell.browse_index_file(id.into(), "plan.pdf", window, cx);
            });
            let asked = first_filter(&shown);
            assert_eq!(asked.name_contains, None, "{id}");
            assert_eq!(asked.roots, roots, "{id}");
        }
    }

    /// Regression: the name alone was blamed when another choice hid the file.
    #[gpui_kit::test]
    fn an_empty_list_names_what_hides_the_files_and_takes_it_back(cx: &mut TestAppContext) {
        let shown = Page::open(vec![root()], (640., 420.), 100, cx);
        shown.press("browse-index-r", cx);
        // Opening the folder asks for its files too; only later answers count here.
        shown.asked();
        let empty = |status: IndexStatus| {
            let mut folder = root();
            folder.status = status;
            CatalogPage {
                total_files: 0,
                files: vec![],
                next_cursor: None,
                has_more: false,
                coverage: vec![(&folder).into()],
                ..page()
            }
        };
        let look = |name: &str,
                    extraction: Option<ExtractionState>,
                    match_case: bool,
                    status: IndexStatus,
                    cx: &mut TestAppContext| {
            let name = name.to_owned();
            shown.change(cx, |shell, window, cx| {
                let view = &mut shell.file_index.browser;
                view.extraction = extraction;
                view.match_case = match_case;
                view.name
                    .update(cx, |input, cx| input.set_value(name, window, cx));
                shell.reload_index_inventory(cx);
            });
            let request_id = asked_for_files(&shown);
            shown.tell(
                IndexEvent::Browsed {
                    request_id,
                    result: Ok(empty(status)),
                },
                cx,
            );
            shown.see(cx, |window| {
                (
                    told(window, "index-inventory-empty").1,
                    window.try_find("inventory-show-every-kind").is_some(),
                    window.try_find("inventory-ignore-case").is_some(),
                )
            })
        };
        let failed = Some(ExtractionState::Failed);
        assert_eq!(
            look("plan", None, false, IndexStatus::Ready, cx),
            (
                "No file here has “plan” in its name. Try a shorter part of it.".into(),
                false,
                false
            )
        );
        assert_eq!(
            look("plan", failed, true, IndexStatus::Ready, cx),
            (
                "No file under “Could not be read” has “plan” in its name. Capital letters have to match.".into(),
                true,
                true
            )
        );
        shown.press("inventory-ignore-case", cx);
        let asked = first_filter(&shown);
        assert!(!asked.match_case);
        assert_eq!(asked.name_contains.as_deref(), Some("plan"));
        look("plan", failed, false, IndexStatus::Ready, cx);
        shown.press("inventory-show-every-kind", cx);
        let asked = first_filter(&shown);
        assert_eq!(asked.extraction, None);
        assert_eq!(asked.name_contains.as_deref(), Some("plan"));
        let (words, ..) = look("plan", None, false, IndexStatus::Scanning, cx);
        assert!(words.contains("Reading is not finished"), "{words}");
        assert!(words.contains("Press Reload"), "{words}");
        let (words, ..) = look("plan", None, false, IndexStatus::Cancelled, cx);
        assert!(words.contains("did not get to the end"), "{words}");
        assert!(!words.contains("Press Reload"), "{words}");
        let (words, ..) = look("", None, false, IndexStatus::Pending, cx);
        assert!(
            words.starts_with("There are no files to show yet."),
            "{words}"
        );
    }
}
