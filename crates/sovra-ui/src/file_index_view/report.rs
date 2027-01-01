//! What could not be read in a folder, and why: the whole list from the last
//! time it was read, a page at a time. It has this one name wherever it opens.

use super::*;
use crate::projects_view::parts;
use gpui_kit::{AnyElement, Role};
use sovra_core::file_index::{NoticeCursor, NoticeKind, NoticePage, NoticeQuery};

pub(super) struct ReportView {
    root: Option<String>,
    filter: Entity<InputState>,
    kind: Option<NoticeKind>,
    match_case: bool,
    cursors: Vec<Option<NoticeCursor>>,
    _filter: gpui_kit::Subscription,
}

impl ReportView {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("Part of a name or a reason"));
        let subscription =
            cx.subscribe_in(&filter, window, |shell, _, event: &InputEvent, _, cx| {
                match event {
                    InputEvent::PressEnter { .. } => shell.reload_scan_report(cx),
                    // The button beside the box says what pressing it does now.
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            });
        Self {
            root: None,
            filter,
            kind: None,
            match_case: false,
            cursors: vec![None],
            _filter: subscription,
        }
    }
}

pub(super) fn active_root(shell: &Shell) -> Option<&str> {
    shell.file_index.report.root.as_deref().filter(|id| {
        shell
            .file_index
            .state
            .roots
            .iter()
            .any(|root| root.id == *id)
    })
}

pub(super) fn close(shell: &mut Shell) {
    shell.file_index.report.root = None;
    shell.file_index.state.report.invalidate();
}

impl Shell {
    /// What was left out of a folder or could not be read, in the place of what
    /// else is known about that folder.
    pub(super) fn open_scan_report(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        opened::arrive(self);
        self.file_index.answers.close();
        self.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
        self.file_index.removing = None;
        self.file_index.semantic_root = None;
        self.file_index.report.root = Some(id.into());
        self.file_index.report.kind = None;
        self.file_index.report.match_case = false;
        self.file_index
            .report
            .filter
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.reload_scan_report(cx);
    }

    /// Back to the folder the report is about.
    fn leave_scan_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.file_index.report.root.clone();
        close(self);
        if browser::is_open(self) && self.file_index.browser.root() == root.as_deref() {
            self.back_to_top_of(crate::knowledge_view::KnowledgePlace::Folders);
            cx.notify();
        } else {
            self.browse_index_folder(root, window, cx);
        }
    }

    fn reload_scan_report(&mut self, cx: &mut Context<Self>) {
        let view = &mut self.file_index.report;
        let Some(root_id) = view.root.clone() else {
            return;
        };
        view.cursors = vec![None];
        let text = view.filter.read(cx).value().trim().to_owned();
        let query = NoticeQuery {
            root_id,
            kind: view.kind,
            contains: (!text.is_empty()).then_some(text),
            match_case: view.match_case,
            cursor: None,
            limit: 40,
        };
        let command = self.file_index.state.report.begin(query);
        self.index_command(command, cx);
    }

    fn scan_report_page(&mut self, next: bool, cx: &mut Context<Self>) {
        let state = &mut self.file_index.state.report;
        if state.loading {
            return;
        }
        let Some(mut query) = state.query.clone() else {
            return;
        };
        let cursors = &mut self.file_index.report.cursors;
        if next {
            let Some(cursor) = state.page.as_ref().and_then(|p| p.next_cursor.clone()) else {
                return;
            };
            cursors.push(Some(cursor));
        } else if cursors.len() > 1 {
            cursors.pop();
        } else {
            return;
        }
        query.cursor = cursors.last().cloned().flatten();
        let command = state.begin(query);
        self.index_command(command, cx);
    }
}

/// Why something is in the report, as something to choose from.
const KINDS: [(&str, &str, Option<NoticeKind>); 5] = [
    ("report-all", "All", None),
    ("report-skipped", "Left out", Some(NoticeKind::Skipped)),
    (
        "report-unreadable",
        "No words in it",
        Some(NoticeKind::Unreadable),
    ),
    (
        "report-failed",
        "Could not be read",
        Some(NoticeKind::Failed),
    ),
    ("report-partial", "Partly read", Some(NoticeKind::Partial)),
];

pub(super) fn render(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let view = &shell.file_index.report;
    let state = &shell.file_index.state.report;
    let back = design::text_button("close-scan-report", "Back to the folder", cx)
        .icon(IconName::ChevronLeft)
        .on_click(cx.listener(|shell, _, window, cx| shell.leave_scan_report(window, cx)));
    let panel = v_flex()
        .id("index-scan-report")
        .test_support()
        .role(Role::Group)
        .aria_label(folder::REPORT)
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(parts::panel_head(
                    back,
                    "index-report-title",
                    folder::REPORT,
                    Vec::new(),
                    cx,
                ))
                .child(bits::note(
                    "index-report-about",
                    format!(
                        "Everything that was left out of {} or not read in full, the last time it was read. A folder that is left out is named once.",
                        words::folder_name(&root.path)
                    ),
                    Role::Note,
                    cx,
                )),
        )
        .child(find(shell, root, cx))
        .children(
            state
                .loading
                .then(|| bits::progress("scan-report-loading", "Getting the list…", cx)),
        )
        .children(state.error.clone().map(|error| {
            parts::problem(
                "scan-report-problem",
                format!("The list cannot be shown now. {error}"),
                Some(
                    design::in_sight(
                        design::calm_button("scan-report-retry", "Try again", cx).on_click(
                            cx.listener(|shell, _, _, cx| shell.reload_scan_report(cx)),
                        ),
                    )
                    .into_any_element(),
                ),
                cx,
            )
        }));
    match &state.page {
        None => panel.into_any_element(),
        Some(page) if page.scan_id.is_none() => panel.child(examples(root, cx)).into_any_element(),
        Some(page) => panel
            .child(entries(view.cursors.len(), state.loading, page, cx))
            .into_any_element(),
    }
}

/// The box for a name or a reason, and what to show.
fn find(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let view = &shell.file_index.report;
    let typed = view.filter.read(cx).value().trim().to_owned();
    let asked = shell
        .file_index
        .state
        .report
        .query
        .as_ref()
        .and_then(|query| query.contains.clone())
        .unwrap_or_default();
    let (words, spoken) = if typed == asked {
        ("Reload", "Reload the list")
    } else {
        ("Find", "Find in the list")
    };
    let root_id = root.id.clone();
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            bits::presses(cx)
                .child(
                    div().flex_1().min_w(t.board.name_least).child(
                        Input::new(&view.filter)
                            .id("index-report-filter")
                            .cleanable(true)
                            .aria_label("Find by name or reason"),
                    ),
                )
                .child(design::in_sight(
                    design::calm_button("reload-scan-report", words, cx)
                        .accessibility_label(spoken)
                        .on_click(cx.listener(|shell, _, _, cx| shell.reload_scan_report(cx))),
                )),
        )
        .children((!typed.is_empty() || view.match_case).then(|| {
            Checkbox::new("report-match-case")
                .cursor_pointer()
                .max_w_full()
                .label("Capital letters have to match")
                .checked(view.match_case)
                .on_click(cx.listener(|shell, checked, _, cx| {
                    shell.file_index.report.match_case = *checked;
                    shell.reload_scan_report(cx);
                }))
        }))
        .child(bits::presses(cx).children(KINDS.map(|(id, label, kind)| {
            design::in_sight(
                bits::choice(id, label, view.kind == kind, cx).on_click(cx.listener(
                    move |shell, _, _, cx| {
                        shell.file_index.report.kind = kind;
                        shell.reload_scan_report(cx);
                    },
                )),
            )
        })))
        .children((root.status != IndexStatus::Scanning).then(|| {
            h_flex().child(design::in_sight(
                design::calm_button("refresh-report-folder", "Read again", cx)
                    .icon(IconName::RefreshCw)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.index_command(
                            IndexCommand::Refresh {
                                root_id: root_id.clone(),
                            },
                            cx,
                        );
                    })),
            ))
        }))
}

/// A folder read by an older Sovra has no list, only a few examples.
fn examples(root: &IndexedRoot, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(bits::progress(
            "scan-report-status",
            if root.issues.is_empty() {
                "There is no list for this folder yet. Read the folder again to make one."
            } else {
                "There is no full list for this folder yet. Read the folder again to make one. These are some of the files:"
            },
            cx,
        ))
        .children(root.issues.iter().enumerate().map(|(index, issue)| {
            bits::note(
                gpui_kit::SharedString::from(format!("index-issue-{}-{index}", root.id)),
                issue.clone(),
                Role::Note,
                cx,
            )
        }))
}

fn entries(
    shown: usize,
    loading: bool,
    page: &NoticePage,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let status = match page.status {
        IndexStatus::Ready => None,
        IndexStatus::Pending => Some("The folder waits to be read, so this is not everything yet."),
        IndexStatus::Scanning => {
            Some("The folder is being read now. Press Reload to see what has come since.")
        }
        IndexStatus::Cancelled => Some("Reading was stopped, so this is not everything."),
        IndexStatus::Interrupted => Some("Reading was cut short, so this is not everything."),
        IndexStatus::Failed => {
            Some("The folder could not be read to the end, so this is not everything.")
        }
    };
    let counts: Vec<String> = [
        (NoticeKind::Skipped, "left out"),
        (NoticeKind::Unreadable, "with no words in it"),
        (NoticeKind::Failed, "could not be read"),
        (NoticeKind::Partial, "partly read"),
    ]
    .into_iter()
    .filter_map(|(kind, what)| {
        let (_, count) = page.counts.iter().find(|(found, _)| *found == kind)?;
        (*count > 0).then(|| {
            format!(
                "{} {what}",
                sovra_core::file_index::ontology::group_digits(*count)
            )
        })
    })
    .collect();
    let pages = shown > 1 || page.next_cursor.is_some();
    let mut counts = counts.join(" · ");
    if pages {
        counts = format!("{counts} · page {shown}");
    }
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .children(status.map(|status| bits::progress("scan-report-status", status, cx)))
        .children(
            (page.has_newer && page.status != IndexStatus::Scanning).then(|| {
                bits::note(
                    "scan-report-newer",
                    "More has come since this list was made. Press Reload to see it.",
                    Role::Note,
                    cx,
                )
            }),
        )
        .children((!counts.is_empty()).then(|| bits::progress("scan-report-counts", counts, cx)))
        .children(page.notices.is_empty().then(|| {
            bits::progress(
                "scan-report-empty",
                if page.counts.iter().all(|(_, count)| *count == 0) {
                    // Only a whole reading can know that nothing is missing.
                    if page.status == IndexStatus::Ready && !page.has_newer {
                        "Nothing was left out, and every file could be read."
                    } else {
                        "Nothing is on the list so far."
                    }
                } else {
                    "Nothing in the list fits what you chose. Choose All, or clear the box."
                },
                cx,
            )
        }))
        .children(page.notices.iter().enumerate().map(|(index, notice)| {
            v_flex()
                .id(("scan-report-row", index))
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .child(
                    div()
                        .id(("scan-report-path", index))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(notice.path.clone())
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::Body, cx)
                        .child(notice.path.clone()),
                )
                .child(bits::note(
                    ("scan-report-message", index),
                    words::noted(&notice.message),
                    Role::Note,
                    cx,
                ))
        }))
        .children(pages.then(|| {
            bits::presses(cx)
                .child(design::in_sight(
                    design::resting(
                        design::calm_button("scan-report-previous", "Previous page", cx),
                        shown <= 1 || loading,
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, _, cx| shell.scan_report_page(false, cx))),
                ))
                .child(design::in_sight(
                    design::resting(
                        design::calm_button("scan-report-next", "Next page", cx),
                        page.next_cursor.is_none() || loading,
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, _, cx| shell.scan_report_page(true, cx))),
                ))
        }))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Page, click_control, root, told};
    use super::*;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{TestAppContext, px, size};
    use sovra_core::{
        Event,
        file_index::{IndexError, IndexEvent, ScanNotice},
        models::InterfaceScale,
    };
    use sovra_runtime::Client;

    fn page() -> NoticePage {
        NoticePage { root_id: "chosen".into(), scan_id: Some(1), status: IndexStatus::Ready, total: 94, has_newer: false, counts: vec![(NoticeKind::Skipped,92),(NoticeKind::Unreadable,1),(NoticeKind::Partial,1)], notices: vec![ScanNotice { sequence: 1,kind:NoticeKind::Skipped,path:format!("{}/.notes", "long-folder/".repeat(40)),message:"Hidden files are switched off. Open folder settings to include them, then refresh.".into() }], next_cursor:Some(NoticeCursor { scan_id:1,after:1,through:94,filter_key:"k".into() }) }
    }

    #[gpui_kit::test]
    fn report_controls_page_filter_and_ignore_old_errors_through_client(cx: &mut TestAppContext) {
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
            click_control(window, cx, "browse-index-chosen");
            click_control(window, cx, "scan-report-chosen");
        })
        .unwrap();
        let request = || {
            std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|command| {
                    if let Command::FileIndex(IndexCommand::Report { request_id, query }) = command
                    {
                        Some((request_id, query))
                    } else {
                        None
                    }
                })
                .unwrap()
        };
        let (id, query) = request();
        assert_eq!(query.root_id, "chosen");
        assert!(query.kind.is_none() && query.cursor.is_none());
        assert!(!query.match_case);
        events
            .send_blocking(Event::FileIndex(IndexEvent::Reported {
                request_id: id,
                result: Ok(page()),
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            click_control(window, cx, "scan-report-next");
        })
        .unwrap();
        let (id, query) = request();
        assert_eq!(query.cursor, page().next_cursor);
        let mut newer = page();
        newer.has_newer = true;
        events
            .send_blocking(Event::FileIndex(IndexEvent::Reported {
                request_id: id,
                result: Ok(newer),
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            click_control(window, cx, "report-partial");
        })
        .unwrap();
        let (_, query) = request();
        assert_eq!(query.kind, Some(NoticeKind::Partial));
        assert!(query.cursor.is_none());
        cx.update_window(window.into(), |_, window, cx| {
            click_control(window, cx, "report-unreadable");
        })
        .unwrap();
        let (old, query) = request();
        assert_eq!(query.kind, Some(NoticeKind::Unreadable));
        assert!(query.cursor.is_none());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell
                    .file_index
                    .report
                    .filter
                    .update(cx, |input, cx| input.set_value("Notes", window, cx));
                cx.notify();
            });
            click_control(window, cx, "report-match-case");
        })
        .unwrap();
        let (_, query) = request();
        assert!(query.match_case && query.cursor.is_none());
        assert_eq!(query.contains.as_deref(), Some("Notes"));
        assert_eq!(query.kind, Some(NoticeKind::Unreadable));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell
                    .file_index
                    .report
                    .filter
                    .update(cx, |input, cx| input.set_value("blank", window, cx));
            });
            click_control(window, cx, "reload-scan-report");
        })
        .unwrap();
        let (current, query) = request();
        assert_eq!(query.contains.as_deref(), Some("blank"));
        events
            .send_blocking(Event::FileIndex(IndexEvent::Reported {
                request_id: old,
                result: Err(IndexError("old error".into())),
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            assert!(shell.read(cx).file_index.state.report.loading);
            assert!(shell.read(cx).file_index.state.report.error.is_none());
            click_control(window, cx, "close-scan-report");
        })
        .unwrap();
        events
            .send_blocking(Event::FileIndex(IndexEvent::Reported {
                request_id: current,
                result: Ok(page()),
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("index-scan-report").is_none());
            assert!(window.find("index-details-chosen").bounds().size.height > px(0.));
            assert!(shell.read(cx).file_index.report.root.is_none());
            assert!(shell.read(cx).file_index.state.report.page.is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scan_reports_fit_minimum_wide_and_double_text_in_both_themes(cx: &mut TestAppContext) {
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
                    shell.open_scan_report("chosen", window, cx);
                    shell.file_index.state.report.page = Some(page());
                    shell.file_index.state.report.loading = false;
                    shell.file_index.report.match_case = true;
                });
                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    Theme::change(mode, Some(window), cx);
                    window.render_frame(cx);
                    window.render_frame(cx);
                    for id in [
                        "index-scan-report",
                        "reload-scan-report",
                        "report-match-case",
                        "refresh-report-folder",
                        "close-scan-report",
                        "report-unreadable",
                        "report-failed",
                        "report-partial",
                        "scan-report-counts",
                        "scan-report-next",
                    ] {
                        let bounds = window.find(id).bounds();
                        assert!(
                            bounds.left() >= px(0.) && bounds.right() <= px(width),
                            "{id} at {scale}%: {bounds:?}"
                        );
                        assert!(bounds.size.height > px(0.), "{id}: {bounds:?}");
                    }
                }
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn what_could_not_be_read_has_one_name_wherever_it_opens(cx: &mut TestAppContext) {
        let mut reading = root();
        reading.id = "reading".into();
        reading.status = IndexStatus::Scanning;
        reading.progress.discovered = 20;
        reading.progress.handled = 10;
        reading.progress.failed = 2;
        let mut clean = root();
        clean.id = "clean".into();
        clean.issues.clear();
        let page = Page::open(vec![root(), reading, clean], (640., 420.), 100, cx);
        let called = |opener: &'static str, cx: &mut TestAppContext| {
            assert_eq!(
                page.see(cx, |window| told(window, opener).1),
                folder::REPORT
            );
            page.press(opener, cx);
            page.see(cx, |window| {
                assert_eq!(told(window, "index-report-title").1, folder::REPORT);
                assert_eq!(told(window, "close-scan-report").1, "Back to the folder");
            });
            page.press("close-scan-report", cx);
            page.see(cx, |window| {
                assert!(window.try_find("index-open-folder").is_some());
            });
            page.press("close-index-inventory", cx);
        };
        page.press("browse-index-chosen", cx);
        called("scan-report-chosen", cx);
        page.press("browse-index-reading", cx);
        called("index-live-problems-reading", cx);
        // Where nothing was left out, the settings still lead to it.
        page.press("browse-index-clean", cx);
        page.press("index-details-clean", cx);
        called("scan-report-clean", cx);
    }

    #[gpui_kit::test]
    fn the_report_says_that_it_loads_why_it_failed_and_what_to_do(cx: &mut TestAppContext) {
        let shown = Page::open(vec![root()], (640., 420.), 100, cx);
        shown.press("browse-index-chosen", cx);
        shown.press("scan-report-chosen", cx);
        let asked = || {
            shown
                .asked()
                .into_iter()
                .find_map(|command| match command {
                    IndexCommand::Report { request_id, .. } => Some(request_id),
                    _ => None,
                })
                .expect("the list is asked for")
        };
        let request_id = asked();
        shown.see(cx, |window| {
            assert_eq!(
                told(window, "scan-report-loading"),
                (Role::Status, "Getting the list…".into())
            );
        });
        shown.tell(
            IndexEvent::Reported {
                request_id,
                result: Err(IndexError("The disk is busy.".into())),
            },
            cx,
        );
        shown.see(cx, |window| {
            assert!(window.try_find("scan-report-loading").is_none());
            assert_eq!(
                told(window, "scan-report-problem"),
                (
                    Role::Alert,
                    "The list cannot be shown now. The disk is busy.".into()
                )
            );
        });
        shown.press("scan-report-retry", cx);
        let request_id = asked();
        // A folder read by an older Sovra has only a few examples.
        let old = NoticePage {
            scan_id: None,
            total: 0,
            counts: vec![],
            notices: vec![],
            next_cursor: None,
            ..page()
        };
        shown.tell(
            IndexEvent::Reported {
                request_id,
                result: Ok(old),
            },
            cx,
        );
        shown.see(cx, |window| {
            assert!(window.try_find("scan-report-problem").is_none());
            assert!(
                told(window, "scan-report-status")
                    .1
                    .contains("Read the folder again")
            );
            assert_eq!(told(window, "index-issue-chosen-2").1, root().issues[2]);
        });
    }

    #[gpui_kit::test]
    fn paging_is_never_called_a_way_back(cx: &mut TestAppContext) {
        let shown = Page::open(vec![root()], (2560., 1440.), 100, cx);
        shown.change(cx, |shell, window, cx| {
            shell.open_scan_report("chosen", window, cx);
            shell.file_index.state.report.page = Some(page());
            shell.file_index.state.report.loading = false;
        });
        shown.see(cx, |window| {
            assert_eq!(told(window, "scan-report-previous").1, "Previous page");
            assert_eq!(told(window, "scan-report-next").1, "Next page");
            // The phones turn such a name into their own way back.
            let back: Vec<_> = window
                .find_all_by_role(Role::Button)
                .into_iter()
                .filter_map(|button| button.label().map(str::to_owned))
                .filter(|label| label.starts_with("Back to"))
                .filter(|label| label.contains("folder") || label.contains("page"))
                .collect();
            assert_eq!(back, ["Back to the folder"]);
        });
    }

    /// Regression: an empty list said so also while nothing was known yet.
    #[gpui_kit::test]
    fn only_a_whole_reading_says_that_nothing_was_left_out(cx: &mut TestAppContext) {
        let shown = Page::open(vec![root()], (1280., 1000.), 100, cx);
        shown.press("browse-index-chosen", cx);
        shown.press("scan-report-chosen", cx);
        for (status, has_newer, whole) in [
            (IndexStatus::Ready, false, true),
            (IndexStatus::Ready, true, false),
            (IndexStatus::Pending, false, false),
            (IndexStatus::Scanning, false, false),
            (IndexStatus::Cancelled, false, false),
            (IndexStatus::Interrupted, false, false),
            (IndexStatus::Failed, false, false),
        ] {
            shown.change(cx, |shell, _, _| {
                shell.file_index.state.report.loading = false;
                shell.file_index.state.report.page = Some(NoticePage {
                    status,
                    has_newer,
                    total: 0,
                    counts: vec![],
                    notices: vec![],
                    next_cursor: None,
                    ..page()
                });
            });
            shown.see(cx, |window| {
                let words = told(window, "scan-report-empty").1;
                assert_eq!(
                    words.contains("every file could be read"),
                    whole,
                    "{status:?}: {words}"
                );
                assert_eq!(told(window, "refresh-report-folder").1, "Read again");
            });
        }
    }
}
