//! The folders a person let Sovra read, and everything in them. Every read and
//! every scan belongs to the runtime.
//!
//! The list stands beside the one thing that is open, or gives its place to it
//! where there is no room for both.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Selectable as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _,
};
use sovra_core::{
    Command, NavTab,
    file_index::{
        IndexCommand, IndexError, IndexEvent, IndexQuery, IndexState, IndexStatus, IndexedRoot,
    },
    skills::{SkillAction, SkillKind},
};

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole},
    shell::Shell,
};

mod answers;
mod bits;
mod browser;
mod folder;
pub(crate) mod knowledge;
mod list;
mod live;
mod opened;
mod report;
mod selection;
mod settings;
mod words;

/// A phone cannot show the computer's own window for choosing a folder.
const ON_THE_COMPUTER: &str = "Add folders on the computer itself. From your phone you can look through the folders that are already here, and search in them.";

const OPEN_ALREADY: &str =
    "A window for choosing folders is open already. Choose your folders there, or close it first.";

pub(crate) struct FileIndexView {
    pub(crate) discovery_source: Option<sovra_core::file_index::PassageRef>,
    knowledge: knowledge::KnowledgeView,
    browser: browser::BrowserView,
    report: report::ReportView,
    answers: answers::AnswersView,
    pub(crate) state: IndexState,
    search: Entity<InputState>,
    _search: gpui_kit::Subscription,
    /// Something to say that is not a problem, such as that folders are being
    /// added. What went wrong is `state.notice`.
    said: Option<gpui_kit::SharedString>,
    removing: Option<String>,
    /// Folder grants whose removal has been confirmed and not yet reported done.
    pending_removal: std::collections::BTreeSet<String>,
    detailed_roots: std::collections::BTreeSet<String>,
    options: std::collections::BTreeMap<String, sovra_core::file_index::ScanOptions>,
    /// "OK to train on" switches pressed but not yet confirmed by a folder list.
    train_marks: std::collections::BTreeMap<String, bool>,
    picker: Option<Task<()>>,
    semantic_root: Option<String>,
    embedding_search: Entity<InputState>,
    _embedding_search: gpui_kit::Subscription,
    /// How much room this part of the page has.
    width: design::WidthClass,
    /// How far down the list was when something was opened from it.
    list_at: gpui_kit::Point<gpui_kit::Pixels>,
}

impl FileIndexView {
    pub(crate) fn apply(&mut self, event: &IndexEvent) {
        self.state.apply(event);
        if let Some(said) = self.answers.apply(event, &self.state.saved_answers) {
            self.said = Some(said.into());
        }
        match event {
            IndexEvent::Roots(roots) => {
                self.pending_removal
                    .retain(|id| roots.iter().any(|root| root.id == *id));
                self.browser.forget_missing(roots);
            }
            IndexEvent::Error(_) => {
                self.pending_removal.clear();
                self.said = None;
            }
            IndexEvent::FoldersAdded(_) => {
                self.state.notice = None;
                self.said = None;
            }
            _ => {}
        }
        if matches!(event, IndexEvent::Error(_)) {
            self.options.clear();
            self.train_marks.clear();
        } else {
            self.train_marks.retain(|id, marked| {
                self.state
                    .roots
                    .iter()
                    .any(|root| root.id == *id && root.train_ok != *marked)
            });
            self.options.retain(|id, options| {
                self.state
                    .roots
                    .iter()
                    .any(|root| root.id == *id && root.scan_options != *options)
            });
        }
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("A word or a few from a file"));
        let search_subscription =
            cx.subscribe_in(&search, window, |shell, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && !shell.file_index.state.searching
                {
                    shell.search_index(cx);
                }
            });
        let embedding_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Part of a helper’s name"));
        let subscription = cx.subscribe_in(
            &embedding_search,
            window,
            |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        Self {
            discovery_source: None,
            knowledge: knowledge::KnowledgeView::new(window, cx),
            browser: browser::BrowserView::new(window, cx),
            report: report::ReportView::new(window, cx),
            answers: answers::AnswersView::default(),
            state: IndexState::default(),
            search,
            _search: search_subscription,
            said: None,
            removing: None,
            pending_removal: std::collections::BTreeSet::new(),
            detailed_roots: std::collections::BTreeSet::new(),
            options: std::collections::BTreeMap::new(),
            train_marks: std::collections::BTreeMap::new(),
            picker: None,
            semantic_root: None,
            embedding_search,
            _embedding_search: subscription,
            width: design::WidthClass::Compact,
            list_at: gpui_kit::Point::default(),
        }
    }
}

/// What a request is answered with when it never left: each one that waits for
/// an answer of its own gets it, so that nothing on the page waits for good.
fn never_sent(command: &IndexCommand, error: &IndexError) -> Option<IndexEvent> {
    let error = error.clone();
    Some(match command {
        IndexCommand::BrowseFindings { request_id, .. } => IndexEvent::Findings {
            request_id: *request_id,
            result: Err(error),
        },
        IndexCommand::BrowseKnowledge { request_id, .. } => IndexEvent::KnowledgeBrowsed {
            request_id: *request_id,
            result: Err(error),
        },
        IndexCommand::KnowledgeEvidence { request_id, .. } => IndexEvent::KnowledgeEvidence {
            request_id: *request_id,
            result: Err(error),
        },
        IndexCommand::Report { request_id, .. } => IndexEvent::Reported {
            request_id: *request_id,
            result: Err(error),
        },
        IndexCommand::Browse { request_id, .. } => IndexEvent::Browsed {
            request_id: *request_id,
            result: Err(error),
        },
        IndexCommand::Preview { request_id, .. } => IndexEvent::Previewed {
            request_id: *request_id,
            result: Err(error),
        },
        IndexCommand::FileVersions { request_id, .. } => IndexEvent::FileVersions {
            request_id: *request_id,
            result: Err(error),
        },
        IndexCommand::ReadVersion { request_id, .. } => IndexEvent::VersionRead {
            request_id: *request_id,
            result: Err(error),
        },
        IndexCommand::SaveAnswer(_)
        | IndexCommand::RemoveAnswer(_)
        | IndexCommand::ListAnswers { .. }
        | IndexCommand::List
        | IndexCommand::ListKnowledge
        | IndexCommand::ReviewKnowledge { .. }
        | IndexCommand::AddRoot { .. }
        | IndexCommand::AddRoots { .. }
        | IndexCommand::Refresh { .. }
        | IndexCommand::Cancel { .. }
        | IndexCommand::SetAutoRefresh { .. }
        | IndexCommand::SetTrainOk { .. }
        | IndexCommand::SetScanOptions { .. }
        | IndexCommand::ConfigureSemantic { .. }
        | IndexCommand::Remove { .. }
        | IndexCommand::Search { .. } => return None,
    })
}

impl Shell {
    pub(crate) fn choose_index_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The phone is told at once, wherever it is. On Knowledge the words also
        // stand on the page of the folders, and that page opens for them.
        let on_a_phone = crate::remote_control_view::decline_phone_action(ON_THE_COMPUTER, cx);
        // A second window would take the place of the first one here, and what a
        // person chooses in the first would go nowhere.
        let why = if on_a_phone {
            ON_THE_COMPUTER
        } else if self.file_index.picker.is_some() {
            OPEN_ALREADY
        } else {
            ""
        };
        if !why.is_empty() {
            self.file_index.said = Some(why.into());
            if self.state.active_tab == NavTab::Knowledge {
                opened::close(self);
                self.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
            } else if !on_a_phone {
                self.skill_menu.notice = Some(why.to_owned());
            }
            cx.notify();
            return;
        }
        let original = self.composer_input.read(cx).value().to_string();
        let session = self.state.session_id.clone();
        let remaining = self
            .skills
            .resolve(&original)
            .ok()
            .flatten()
            .filter(|call| call.skill.kind == SkillKind::Action(SkillAction::IndexFolder))
            .map(|call| call.arguments.to_owned());
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add selected folders".into()),
        });
        self.file_index.picker = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.file_index.picker = None;
                if shell.file_index.said.as_deref() == Some(OPEN_ALREADY) {
                    shell.file_index.said = None;
                }
                if shell.skill_menu.notice.as_deref() == Some(OPEN_ALREADY) {
                    shell.skill_menu.notice = None;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if !paths.is_empty() {
                            if shell.state.session_id == session
                                && shell.composer_input.read(cx).value().as_ref() == original
                                && let Some(remaining) = remaining
                            {
                                shell.fill_composer_draft(&remaining, window, cx);
                            }
                            shell.add_index_folders(paths, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        shell.file_index.state.notice =
                            Some("The window for choosing folders could not open. Press Add folders to try again.".into());
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn index_command(&mut self, command: IndexCommand, cx: &mut Context<Self>) {
        let asked = command.clone();
        if let Err(error) = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::FileIndex(command))
        {
            let error = IndexError(error.to_string());
            if let Some(event) = never_sent(&asked, &error) {
                self.file_index.state.apply(&event);
            }
            // Through the view, not the reducer alone: nothing was sent, so a
            // folder must not stay on "Being forgotten…" and no unconfirmed tick
            // stays shown.
            self.file_index.apply(&IndexEvent::Error(error.to_string()));
        }
        cx.notify();
    }

    fn change_index_options(
        &mut self,
        id: &str,
        update: impl FnOnce(&mut sovra_core::file_index::ScanOptions),
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self
            .file_index
            .state
            .roots
            .iter()
            .find(|root| root.id == id)
        else {
            return;
        };
        let mut options = self
            .file_index
            .options
            .get(id)
            .copied()
            .unwrap_or(root.scan_options);
        update(&mut options);
        self.file_index.options.insert(id.into(), options);
        self.index_command(
            IndexCommand::SetScanOptions {
                root_id: id.into(),
                options,
            },
            cx,
        );
    }

    fn search_index(&mut self, cx: &mut Context<Self>) {
        let query = IndexQuery {
            text: self.file_index.search.read(cx).value().to_string(),
            roots: vec![],
            path_prefix: None,
            limit: 20,
        };
        let wrong = if query.text.trim().is_empty() {
            Some("Type a word from a file first, then press Search.".to_owned())
        } else {
            query.validate().err().map(|error| error.to_string())
        };
        if let Some(wrong) = wrong {
            // Nothing was sent and nothing failed, so this is no error event: one
            // would take a folder that is being forgotten, and choices that are
            // still being saved, for things that went wrong.
            self.file_index.state.forget_search();
            self.file_index.state.notice = Some(wrong);
            cx.notify();
            return;
        }
        let request_id = self.file_index.state.begin_search();
        self.index_command(IndexCommand::Search { request_id, query }, cx);
    }
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let beside = shell.file_index.width.fits_detail_pane();
    let opened = opened::render(shell, !beside, cx).map(|opened| {
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .children(list::news(shell, cx))
            .child(opened)
    });
    let page = div()
        .id("file-index-panel")
        .test_support()
        .relative()
        .w_full()
        .min_w_0()
        .child(design::width_probe(cx, |shell: &mut Shell| {
            &mut shell.file_index.width
        }));
    match opened {
        None => page.child(list::render(shell, true, cx)),
        Some(opened) if !beside => page.child(opened),
        Some(opened) => page.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.medium)
                .child(
                    div()
                        .flex_shrink_0()
                        .w(t.layout.detail_width)
                        .min_w_0()
                        .child(list::render(shell, false, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(t.space.medium)
                        .sovra_surface(Surface::Matte, cx)
                        .child(opened),
                ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px, size};
    use sovra_core::{
        Event,
        file_index::{IndexEvent, IndexProgress},
        models::InterfaceScale,
    };
    use sovra_runtime::Client;

    pub(super) fn root() -> IndexedRoot {
        IndexedRoot {
            id: "chosen".into(),
            path: format!("/selected/{}/notes", "long-folder-name".repeat(24)).into(),
            status: IndexStatus::Ready,
            progress: IndexProgress::default(),
            issues: (0..12).map(|n| format!("File {n}: contents could not be read. Check its format and refresh to retry.")).collect(),
            completed_at: Some(42),
            auto_refresh: true,
            scan_options: sovra_core::file_index::ScanOptions::default(), train_ok: false,
        }
    }

    pub(super) fn click_control(
        window: &mut Window,
        cx: &mut gpui_kit::App,
        id: impl Into<gpui_kit::ElementId>,
    ) {
        let id = id.into();
        for _ in 0..100 {
            // The second frame is drawn for the width the first one measured.
            window.render_frame(cx);
            window.render_frame(cx);
            let control = window.find(id.clone());
            let page = window.find("sovra-knowledge-view").bounds();
            let middle = control.bounds().center().y;
            if control.visible() && middle > page.top() && middle < page.bottom() {
                window.click(id, cx);
                return;
            }
            window.scroll(
                "sovra-knowledge-view",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), page.center().y - middle)),
                cx,
            );
        }
        panic!("control did not become visible: {id:?}");
    }

    /// The page of the folders, in a window of its own.
    pub(super) struct Page {
        window: gpui_kit::WindowHandle<Root>,
        pub(super) shell: Entity<Shell>,
        commands: async_channel::Receiver<Command>,
        events: async_channel::Sender<Event>,
    }

    impl Page {
        pub(super) fn open(
            roots: Vec<IndexedRoot>,
            (width, height): (f32, f32),
            scale: u16,
            cx: &mut TestAppContext,
        ) -> Self {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                crate::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let page = Self {
                window,
                shell: shell.unwrap(),
                commands,
                events,
            };
            page.tell(IndexEvent::Roots(roots), cx);
            page.change(cx, |shell, _, cx| {
                shell.select_tab(NavTab::Knowledge, cx);
                shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
            });
            page
        }

        pub(super) fn tell(&self, event: IndexEvent, cx: &mut TestAppContext) {
            self.events.send_blocking(Event::FileIndex(event)).unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
        }

        pub(super) fn change(
            &self,
            cx: &mut TestAppContext,
            change: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
        ) {
            cx.update_window(self.window.into(), |_, window, cx| {
                self.shell.update(cx, |shell, cx| {
                    change(shell, window, cx);
                    cx.notify();
                });
            })
            .unwrap();
        }

        pub(super) fn see<T>(
            &self,
            cx: &mut TestAppContext,
            look: impl FnOnce(&mut Window) -> T,
        ) -> T {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
                look(window)
            })
            .unwrap()
        }

        pub(super) fn press(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) {
            cx.update_window(self.window.into(), |_, window, cx| {
                click_control(window, cx, id);
            })
            .unwrap();
        }

        /// What was asked of the folders since the last time this was called.
        pub(super) fn asked(&self) -> Vec<IndexCommand> {
            std::iter::from_fn(|| self.commands.try_recv().ok())
                .filter_map(|command| match command {
                    Command::FileIndex(command) => Some(command),
                    _ => None,
                })
                .collect()
        }
    }

    /// What a person reads, and hears, for one thing on the page.
    pub(super) fn told(
        window: &mut Window,
        id: impl Into<gpui_kit::ElementId>,
    ) -> (gpui_kit::Role, String) {
        let found = window.find(id);
        (
            found.role().expect("it has a role"),
            found.label().expect("it has a name").to_owned(),
        )
    }

    #[gpui_kit::test]
    fn file_search_reports_empty_results_and_enter_submits_once(cx: &mut TestAppContext) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.file_index.apply(&IndexEvent::Roots(vec![root()]));
                shell.select_tab(NavTab::Knowledge, cx);
                shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
                shell.file_index.search.update(cx, |input, cx| {
                    input.set_value("tea", window, cx);
                    cx.emit(InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    });
                });
            });
        })
        .unwrap();
        cx.run_until_parked();
        let requests: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| {
                if let Command::FileIndex(IndexCommand::Search { request_id, query }) = command {
                    Some((request_id, query))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].1.text, "tea");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("index-search-result").label(),
                Some("Looking in your files…")
            );
            assert!(window.try_find("choose-semantic-chosen").is_none());
            assert!(
                window.find("index-capture-summary").bounds().top()
                    < window.find("search-index").bounds().top()
            );
            assert!(
                window.find("search-index").bounds().top()
                    < window.find("index-capture-status-chosen").bounds().top()
            );
            let search = shell.read(cx).file_index.search.clone();
            search.update(cx, |_, cx| {
                cx.emit(InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                });
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|command| matches!(command, Command::FileIndex(IndexCommand::Search { .. })))
        );
        events
            .send_blocking(Event::FileIndex(IndexEvent::Results {
                request_id: requests[0].0,
                passages: vec![],
            }))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("index-search-result")
                    .label()
                    .unwrap()
                    .starts_with("Nothing in your files has these words.")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_failed_search_never_displays_previous_results(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.select_tab(NavTab::Knowledge, cx);
                shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
                shell.file_index.apply(&IndexEvent::Roots(vec![root()]));
                let request_id = shell.file_index.state.begin_search();
                shell.file_index.apply(&IndexEvent::Results {
                    request_id,
                    passages: vec![sovra_core::file_index::IndexPassage {
                        reference: sovra_core::file_index::PassageRef {
                            root_id: "chosen".into(),
                            file_id: "file".into(),
                            version_id: "v1".into(),
                            ordinal: 0,
                        },
                        path: "notes.txt".into(),
                        text: "I prefer tea without sugar.".into(),
                        start_line: 1,
                        end_line: 1,
                        mime_type: "text/plain".into(),
                        note: None,
                        observed_at: 1,
                        modified_at: None,
                    }],
                });
            });
            window.render_frame(cx);
            assert!(window.try_find(("index-search-passage", 0usize)).is_some());
            assert!(
                window
                    .find("index-search-result")
                    .label()
                    .unwrap()
                    .starts_with("Found in 1 place.")
            );
            shell.update(cx, |shell, cx| {
                shell.file_index.state.begin_search();
                shell.file_index.apply(&IndexEvent::Error(
                    "Search could not finish. Try again.".into(),
                ));
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.try_find(("index-search-passage", 0usize)).is_none());
            assert!(window.try_find("index-search-result").is_none());
            shell.update(cx, |shell, cx| {
                let passages = shell.file_index.state.passages.clone();
                let request_id = shell.file_index.state.begin_search();
                shell.file_index.apply(&IndexEvent::Results {
                    request_id,
                    passages,
                });
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.try_find(("index-search-passage", 0usize)).is_some());
            shell.update(cx, |shell, cx| {
                shell
                    .file_index
                    .search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                shell.search_index(cx);
            });
            window.render_frame(cx);
            assert!(
                window.try_find(("index-search-passage", 0usize)).is_none(),
                "An invalid new search must not retain previous matches."
            );
            assert!(window.try_find("index-search-result").is_none());
        })
        .unwrap();
        drop(commands);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell
                    .file_index
                    .search
                    .update(cx, |input, cx| input.set_value("coffee", window, cx));
                shell.search_index(cx);
                assert!(
                    !shell.file_index.state.searching,
                    "A disconnected runtime must not leave search stuck."
                );
                assert!(shell.file_index.state.notice.is_some());
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn controls_send_pause_refresh_and_confirmed_removal_without_touching_sources(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let mut incomplete = root();
        incomplete.status = IndexStatus::Failed;
        events
            .send_blocking(Event::FileIndex(IndexEvent::Roots(vec![incomplete])))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.select_tab(NavTab::Knowledge, cx);
                shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
            });
            click_control(window, cx, "browse-index-chosen");
            window.render_frame(cx);
            assert!(window.find("index-recovery-chosen").bounds().size.height > px(0.));
            assert!(
                window.try_find("automatic-index-chosen").is_none(),
                "what can be changed waits behind one press"
            );
            for id in [
                "refresh-index-chosen",
                "index-details-chosen",
                "automatic-index-chosen",
                "index-hidden-chosen",
                "index-documents-2-chosen",
                "index-documents-0-chosen",
                "index-train-ok-chosen",
                "remove-index-chosen",
            ] {
                click_control(window, cx, id);
            }
            // The switch shows the new choice before the folder list confirms it.
            assert_eq!(
                shell.read(cx).file_index.train_marks.get("chosen"),
                Some(&true)
            );
            assert!(shell.read(cx).file_index.detailed_roots.contains("chosen"));
            assert!(shell.read(cx).file_index.removing.is_some());
        })
        .unwrap();
        let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            sent.contains(&Command::FileIndex(IndexCommand::SetAutoRefresh {
                root_id: "chosen".into(),
                enabled: false
            }))
        );
        assert!(sent.contains(&Command::FileIndex(IndexCommand::Refresh {
            root_id: "chosen".into()
        })));
        assert!(sent.contains(&Command::FileIndex(IndexCommand::SetTrainOk {
            root_id: "chosen".into(),
            enabled: true
        })));
        let options: Vec<_> = sent
            .iter()
            .filter_map(|command| {
                if let Command::FileIndex(IndexCommand::SetScanOptions { options, .. }) = command {
                    Some(*options)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(options.len(), 3);
        assert!(options.iter().all(|options| options.include_hidden));
        assert_eq!(
            options[1].documents,
            sovra_core::file_index::DocumentBudget::Large
        );
        assert_eq!(
            options[2].documents,
            sovra_core::file_index::DocumentBudget::LowerMemory
        );
        assert!(
            !sent
                .iter()
                .any(|command| matches!(command, Command::FileIndex(IndexCommand::Remove { .. })))
        );
        cx.update_window(window.into(), |_, window, cx| {
            click_control(window, cx, "confirm-remove-index-chosen");
            window.render_frame(cx);
            assert!(
                window.find("index-removing-chosen").bounds().size.height > px(0.),
                "confirming removal says the folder is being removed"
            );
            assert!(shell.read(cx).file_index.pending_removal.contains("chosen"));
        })
        .unwrap();
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::FileIndex(IndexCommand::Remove { root_id }) if root_id == "chosen")));
        events
            .send_blocking(Event::FileIndex(IndexEvent::Roots(vec![])))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("index-removing-chosen").is_none());
            assert!(window.try_find("index-open-folder").is_none());
            assert!(window.try_find("index-folder").is_some());
            assert_eq!(shell.read(cx).file_index.pending_removal.len(), 0);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn saving_a_folder_answer_shows_the_file_passage_and_read_date(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.file_index.apply(&IndexEvent::Roots(vec![root()]));
                shell.select_tab(NavTab::Knowledge, cx);
                shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
            });
            window.render_frame(cx);
            assert!(window.try_find(("save-dated-answer", 0usize)).is_none());
            assert!(window.try_find(("saved-dated-answer", 0usize)).is_none());
            shell.update(cx, |shell, _cx| {
                let request_id = shell.file_index.state.begin_search();
                shell.file_index.apply(&IndexEvent::Results {
                    request_id,
                    passages: vec![sovra_core::file_index::IndexPassage {
                        reference: sovra_core::file_index::PassageRef {
                            root_id: "chosen".into(),
                            file_id: "file".into(),
                            version_id: "version-read".into(),
                            ordinal: 0,
                        },
                        path: "keeper-note.txt".into(),
                        text: "The allotment levy is forty-two dinars.".into(),
                        start_line: 3,
                        end_line: 4,
                        mime_type: "text/plain".into(),
                        note: None,
                        observed_at: 1_700_000_000,
                        modified_at: Some(1_600_000_000),
                    }],
                });
            });
            window.render_frame(cx);
            window.click(("save-dated-answer", 0usize), cx);
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|c| matches!(c, Command::FileIndex(IndexCommand::SaveAnswer(r)) if r.version_id=="version-read")));
            shell.update(cx, |shell, cx| {
                let answer=sovra_core::file_index::DatedAnswer::save(&shell.file_index.state.passages[0]).unwrap();
                shell.file_index.apply(&IndexEvent::AnswerSaved(answer));
                cx.notify();
            });
            window.render_frame(cx);
            let line = told(window, ("saved-dated-answer", 0usize)).1;
            assert!(line.contains("keeper-note.txt"), "{line}");
            assert!(line.contains("forty-two dinars"), "{line}");
            assert!(line.contains("14 November 2023"), "{line}");
            click_control(window, cx, ("saved-dated-answer", 0usize));
            window.render_frame(cx);
            let words = [
                "saved-answer-text",
                "saved-answer-file",
                "saved-answer-read",
            ]
            .map(|id| told(window, id).1)
            .join(" ");
            assert!(words.contains("keeper-note.txt"), "{words}");
            assert!(words.contains("lines 3–4"), "{words}");
            assert!(words.contains("forty-two dinars"), "{words}");
            assert!(
                words.contains("These are the words as they were on 14 November 2023."),
                "{words}"
            );
            assert!(
                words.contains("A later change to the file does not change them here."),
                "{words}"
            );
            assert!(!words.contains("13 September 2020"), "{words}");
            let lower = words.to_ascii_lowercase();
            assert!(!lower.contains("market"), "{words}");
            assert!(!lower.contains("licen"), "{words}");
            assert!(!lower.contains("industry"), "{words}");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn completed_scans_surface_notices_before_opening_folder_settings(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let with_notes = root();
        let mut clean = root();
        clean.issues.clear();
        let mut skipped = clean.clone();
        skipped.progress.skipped = 1;
        cx.update_window(window.into(), |_, window, cx| {
            for (root, visible) in [(with_notes, true), (clean, false), (skipped, true)] {
                shell.update(cx, |shell, cx| {
                    shell.file_index.apply(&IndexEvent::Roots(vec![root]));
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
                    shell.browse_index_folder(Some("chosen".into()), window, cx);
                });
                window.render_frame(cx);
                window.render_frame(cx);
                assert_eq!(window.try_find("index-attention-chosen").is_some(), visible);
                assert!(shell.read(cx).file_index.detailed_roots.is_empty());
            }
            click_control(window, cx, "scan-report-chosen");
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command,
            Command::FileIndex(IndexCommand::Report { query, .. }) if query.root_id == "chosen"))
        );
    }

    #[gpui_kit::test]
    fn long_folder_paths_and_controls_fit_minimum_wide_and_double_text_sizes(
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
                    let mut incomplete = root();
                    incomplete.status = IndexStatus::Failed;
                    shell
                        .file_index
                        .state
                        .apply(&IndexEvent::Roots(vec![incomplete]));
                    shell.file_index.detailed_roots.insert("chosen".into());
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
                });
                let list = [
                    "file-index-panel",
                    "index-folder",
                    "index-capture-summary",
                    "search-index",
                    "browse-all-indexed-files",
                    "browse-index-chosen",
                    "index-capture-status-chosen",
                ];
                let folder = [
                    "close-index-inventory",
                    "index-open-title",
                    "index-path-chosen",
                    "index-attention-chosen",
                    "index-recovery-chosen",
                    "refresh-index-chosen",
                    "scan-report-chosen",
                    "index-details-chosen",
                    "automatic-index-chosen",
                    "index-hidden-chosen",
                    "index-generated-chosen",
                    "index-documents-0-chosen",
                    "index-documents-1-chosen",
                    "index-documents-2-chosen",
                    "choose-semantic-chosen",
                    "semantic-chooser",
                    "index-train-ok-chosen",
                    "confirm-remove-index-chosen",
                    "keep-index-chosen",
                ];
                for (open, ids) in [(false, list.as_slice()), (true, folder.as_slice())] {
                    shell.update(cx, |shell, cx| {
                        if open {
                            shell.browse_index_folder(Some("chosen".into()), window, cx);
                            shell.file_index.semantic_root = Some("chosen".into());
                            shell.file_index.removing = Some("chosen".into());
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

    #[gpui_kit::test]
    fn a_folder_opens_beside_the_list_or_in_its_place_and_the_list_comes_back(
        cx: &mut TestAppContext,
    ) {
        for (area, scale, beside) in [
            ((640., 420.), 100, false),
            ((2560., 1440.), 100, true),
            ((640., 420.), 200, false),
        ] {
            let page = Page::open(vec![root()], area, scale, cx);
            page.press("browse-index-chosen", cx);
            page.see(cx, |window| {
                let folder = window.find("index-open-folder").bounds();
                let list = window.try_find("index-folder-list");
                assert_eq!(list.is_some(), beside, "{area:?} at {scale}%");
                if let Some(list) = list {
                    assert!(list.bounds().right() <= folder.left(), "{list:?}");
                }
                assert_eq!(told(window, "index-open-title").1, "notes");
                assert_eq!(told(window, "close-index-inventory").1, "Back to folders");
            });
            page.press("close-index-inventory", cx);
            page.see(cx, |window| {
                assert!(window.try_find("index-open-folder").is_none());
                assert!(window.try_find("browse-index-chosen").is_some());
            });
        }
    }

    #[gpui_kit::test]
    fn the_helper_chooser_opens_right_under_its_own_button(cx: &mut TestAppContext) {
        let mut second = root();
        second.id = "second".into();
        second.path = "/selected/second".into();
        for area in [(640., 420.), (2560., 1440.)] {
            let page = Page::open(vec![root(), second.clone()], area, 100, cx);
            page.press("browse-index-chosen", cx);
            page.press("index-details-chosen", cx);
            page.press("choose-semantic-chosen", cx);
            page.see(cx, |window| {
                let button = window.find("choose-semantic-chosen").bounds();
                let chooser = window.find("semantic-chooser").bounds();
                let next = window.find("index-train-ok-chosen").bounds();
                assert!(chooser.top() >= button.bottom(), "{button:?} {chooser:?}");
                assert!(
                    chooser.top() - button.bottom() < button.size.height,
                    "nothing stands between the press and what it opens: {button:?} {chooser:?}"
                );
                assert!(chooser.bottom() <= next.top(), "{chooser:?} {next:?}");
            });
            page.press("choose-semantic-chosen", cx);
            page.see(cx, |window| {
                assert!(window.try_find("semantic-chooser").is_none());
            });
        }
    }

    #[gpui_kit::test]
    fn see_every_file_is_not_offered_again_inside_what_it_opens(cx: &mut TestAppContext) {
        for (area, beside) in [((640., 420.), false), ((2560., 1440.), true)] {
            let page = Page::open(vec![root()], area, 100, cx);
            page.press("browse-all-indexed-files", cx);
            page.see(cx, |window| {
                let opened = window.find("index-every-file").bounds();
                let offers = window.find_all("browse-all-indexed-files");
                assert_eq!(offers.len(), usize::from(beside));
                for offer in offers {
                    assert!(offer.bounds().right() <= opened.left());
                }
            });
        }
    }

    #[gpui_kit::test]
    fn what_goes_wrong_is_said_where_the_person_is(cx: &mut TestAppContext) {
        for area in [(640., 420.), (2560., 1440.)] {
            let page = Page::open(vec![root()], area, 100, cx);
            page.press("browse-index-chosen", cx);
            page.tell(IndexEvent::Error("The folder is not there.".into()), cx);
            page.see(cx, |window| {
                // Beside the list it is not said twice.
                assert_eq!(window.find_all("index-notice").len(), 1, "{area:?}");
                assert!(window.try_find("index-open-folder").is_some());
                assert_eq!(
                    told(window, "index-notice"),
                    (gpui_kit::Role::Alert, "The folder is not there.".into())
                );
            });
            page.press("index-notice-close", cx);
            page.see(cx, |window| {
                assert!(window.try_find("index-notice").is_none());
            });
        }
    }

    #[gpui_kit::test]
    fn a_phone_is_told_on_the_page_that_folders_are_added_on_the_computer(cx: &mut TestAppContext) {
        let by_phone = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            crate::remote_control_view::set_remote_input(true, cx);
            shell.choose_index_folder(window, cx);
            crate::remote_control_view::set_remote_input(false, cx);
            assert!(shell.file_index.picker.is_none());
        };
        let page = Page::open(vec![root()], (640., 420.), 100, cx);
        page.press("browse-index-chosen", cx);
        page.change(cx, by_phone);
        page.see(cx, |window| {
            assert!(window.try_find("index-open-folder").is_none());
            assert_eq!(
                told(window, "index-said"),
                (gpui_kit::Role::Status, ON_THE_COMPUTER.into())
            );
        });
        // Anywhere else the phone gets the words, and the page stays as it is.
        page.change(cx, |shell, window, cx| {
            shell.select_tab(NavTab::Skills, cx);
            by_phone(shell, window, cx);
            assert_eq!(shell.state.active_tab, NavTab::Skills);
        });
        assert!(
            !page
                .asked()
                .iter()
                .any(|command| matches!(command, IndexCommand::AddRoots { .. }))
        );
    }

    /// Words of the people who make Sovra, which nobody else has to know.
    const MAKERS_WORDS: [&str; 24] = [
        "index",
        "indexed",
        "indexing",
        "root",
        "roots",
        "scan",
        "scans",
        "scanned",
        "scanning",
        "passage",
        "passages",
        "excerpt",
        "entity",
        "evidence",
        "provenance",
        "embedding",
        "embeddings",
        "inventory",
        "mime",
        "persona",
        "extraction",
        "extracted",
        "catalogue",
        "bytes",
    ];

    fn no_makers_words(window: &mut Window, place: &str) {
        for element in window.within("file-index-panel").elements() {
            let words = element.label().unwrap_or_default().to_lowercase();
            for word in words.split(|letter: char| !letter.is_alphanumeric()) {
                assert!(!MAKERS_WORDS.contains(&word), "{place}: {words}");
            }
        }
    }

    #[gpui_kit::test]
    fn the_page_speaks_in_words_a_person_uses(cx: &mut TestAppContext) {
        let empty = Page::open(vec![], (2560., 1440.), 100, cx);
        empty.see(cx, |window| {
            no_makers_words(window, "first use");
            let about = told(window, "index-folders-about").1;
            assert!(about.contains("on this computer"), "{about}");
            assert!(window.try_find("index-folder").is_some());
            assert!(window.try_find("search-index").is_none());
        });
        let mut folder = root();
        folder.path = "/home/ann/Documents/Recipes".into();
        folder.progress.indexed = 300;
        folder.progress.failed = 2;
        let mut reading = folder.clone();
        reading.id = "reading".into();
        reading.status = IndexStatus::Scanning;
        reading.progress.discovered = 300;
        reading.progress.handled = 120;
        reading.progress.walk_complete = true;
        let page = Page::open(vec![folder, reading], (2560., 1440.), 100, cx);
        page.see(cx, |window| {
            no_makers_words(window, "the list");
            let (role, words) = told(window, "index-capture-status-reading");
            assert_eq!(role, gpui_kit::Role::Status);
            assert_eq!(words, "Reading, 120 of 300 files");
            assert_eq!(
                told(window, "index-capture-status-chosen").1,
                "Read, 300 files. 2 files could not be read"
            );
        });
        page.press("browse-index-reading", cx);
        page.see(cx, |window| no_makers_words(window, "a folder being read"));
        page.press("browse-index-chosen", cx);
        page.press("index-details-chosen", cx);
        page.press("remove-index-chosen", cx);
        page.see(cx, |window| {
            no_makers_words(window, "the settings of a folder");
            let ask = told(window, "index-remove-ask").1;
            assert!(ask.contains("Your files are not touched"), "{ask}");
            assert!(ask.contains("Sovra forgets what it read"), "{ask}");
        });
    }

    /// Regression: each press opened one more window, and only what was chosen in
    /// the last one was added.
    #[gpui_kit::test]
    fn a_second_press_points_to_the_window_for_choosing_that_is_open(cx: &mut TestAppContext) {
        let page = Page::open(vec![root()], (1280., 1000.), 100, cx);
        page.asked();
        page.change(cx, |shell, window, cx| {
            shell.choose_index_folder(window, cx);
            shell.choose_index_folder(window, cx);
        });
        page.see(cx, |window| {
            assert_eq!(
                told(window, "index-said"),
                (gpui_kit::Role::Status, OPEN_ALREADY.into())
            );
        });
        cx.simulate_path_prompt_response(|_| Some(vec!["/chosen/garden".into()]));
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_paths(), "there is only one window");
        assert!(matches!(
            page.asked().as_slice(),
            [IndexCommand::AddRoots { paths }] if paths == &[std::path::PathBuf::from("/chosen/garden")]
        ));
        // It is closed now, so the next press opens one again.
        page.change(cx, |shell, window, cx| {
            shell.choose_index_folder(window, cx);
        });
        assert!(cx.did_prompt_for_paths());
    }

    /// Regression: an empty search passed for a failure of everything that was
    /// still waiting, and a folder being forgotten looked normal again.
    #[gpui_kit::test]
    fn an_empty_search_leaves_what_is_still_waiting_alone(cx: &mut TestAppContext) {
        let page = Page::open(vec![root()], (2560., 1440.), 100, cx);
        page.press("browse-index-chosen", cx);
        page.press("index-details-chosen", cx);
        page.press("index-hidden-chosen", cx);
        page.press("index-train-ok-chosen", cx);
        page.press("remove-index-chosen", cx);
        page.press("confirm-remove-index-chosen", cx);
        let long = "word ".repeat(4000);
        for words in ["", long.as_str()] {
            page.change(cx, |shell, window, cx| {
                shell.file_index.search.update(cx, |input, cx| {
                    input.set_value(words.to_owned(), window, cx);
                });
            });
            page.asked();
            page.press("search-index", cx);
            assert!(
                !page
                    .asked()
                    .iter()
                    .any(|command| matches!(command, IndexCommand::Search { .. }))
            );
            page.see(cx, |window| {
                assert_eq!(told(window, "index-notice").0, gpui_kit::Role::Alert);
                assert!(window.try_find("index-removing-chosen").is_some());
                assert!(window.try_find("remove-index-chosen").is_none());
                assert_eq!(
                    told(window, "index-capture-status-chosen").1,
                    "Being forgotten…"
                );
            });
            page.change(cx, |shell, _, _| {
                let view = &shell.file_index;
                assert!(view.pending_removal.contains("chosen"));
                assert!(view.options["chosen"].include_hidden);
                assert!(view.train_marks["chosen"]);
            });
        }
    }
}
