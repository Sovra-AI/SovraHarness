//! One folder, opened: how reading it goes, what it holds, and folded away what
//! can be changed about it.

use super::*;
use crate::projects_view::parts;
use gpui_kit::{AnyElement, Role, SharedString};

pub(super) fn id(name: &str, root: &IndexedRoot) -> SharedString {
    format!("{name}-{}", root.id).into()
}

/// Whether something in the folder was left out or could not be read.
fn has_gaps(root: &IndexedRoot) -> bool {
    !root.issues.is_empty() || root.progress.skipped > 0 || root.progress.failed > 0
}

/// What to do about a reading that ended before it was through. Only a folder
/// that could not be read has to be looked for: a stopped one is where it was.
fn cut_short(root: &IndexedRoot) -> Option<&'static str> {
    match root.status {
        IndexStatus::Cancelled => Some(
            "Reading was stopped before it was through. What was read before can still be found, but it may be older than your files. Read it again to finish.",
        ),
        IndexStatus::Interrupted => Some(
            "Reading was cut short, for example because Sovra was closed. What was read before can still be found, but it may be older than your files. Read it again to finish.",
        ),
        IndexStatus::Failed => Some(
            "What was read before can still be found, but it may be older than your files. Check that the folder is there and can be opened, and read it again.",
        ),
        IndexStatus::Pending | IndexStatus::Scanning | IndexStatus::Ready => None,
    }
}

/// Sovra does not look for changes in this folder, and the press that makes it
/// do so again. It stands on the page, because Stop brings this about too.
fn paused(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if words::kept_up(&shell.file_index.state, root) {
        return None;
    }
    let root_id = root.id.clone();
    let resume = design::calm_button(id("resume-index", root), "Resume updates", cx)
        .accessibility_label(format!(
            "Resume updates of {}",
            words::folder_name(&root.path)
        ))
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.index_command(
                IndexCommand::SetAutoRefresh {
                    root_id: root_id.clone(),
                    enabled: true,
                },
                cx,
            );
        }));
    Some(
        bits::presses(cx)
            .child(div().min_w_0().child(bits::progress(
                id("index-paused", root),
                "Updates are paused. What was read stays, and a change in a file is not noticed.",
                cx,
            )))
            .child(design::in_sight(resume))
            .into_any_element(),
    )
}

pub(super) fn render(
    shell: &Shell,
    root: &IndexedRoot,
    narrow: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let name = words::folder_name(&root.path);
    let leaving = shell.file_index.pending_removal.contains(&root.id);
    let path = root.path.display().to_string();
    let panel = v_flex()
        .id("index-open-folder")
        .test_support()
        .role(Role::Group)
        .aria_label(name.clone())
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(parts::panel_head(
                    browser::leave(narrow, cx),
                    "index-open-title",
                    name,
                    Vec::new(),
                    cx,
                ))
                .child(bits::note(id("index-path", root), path, Role::Note, cx)),
        );
    if leaving {
        return panel
            .child(bits::progress(
                id("index-removing", root),
                "Sovra is forgetting this folder. Your files stay where they are.",
                cx,
            ))
            .into_any_element();
    }
    panel
        .child(reading(shell, root, cx))
        .child(settings::render(shell, root, cx))
        .child(browser::render(shell, cx))
        .into_any_element()
}

/// How reading goes, and the next step where there is one.
fn reading(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let part = v_flex().w_full().min_w_0().items_start().gap(t.space.small);
    if root.status == IndexStatus::Scanning {
        return part
            .child(live::reading_panel(root, cx))
            .children(paused(shell, root, cx))
            .into_any_element();
    }
    let (words, _) = words::reading(&shell.file_index.state, root);
    let mut part = part
        .child(bits::progress("index-folder-status", words, cx))
        .children(live::found_summary(root, cx))
        .children(
            words::last_reading(root)
                .map(|last| bits::note("index-last-reading", last, Role::Note, cx)),
        );
    if let Some(advice) = cut_short(root) {
        let wrong = root.status == IndexStatus::Failed;
        part = part.child(
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .p(t.space.small)
                .rounded(t.radius.card)
                .bg(if wrong { t.board.failed_soft } else { t.subtle })
                .child(bits::note(
                    id("index-recovery", root),
                    advice,
                    if wrong { Role::Alert } else { Role::Note },
                    cx,
                ))
                .child(read_again(root, cx)),
        );
    }
    part = part.children(paused(shell, root, cx));
    if has_gaps(root) {
        part = part.child(
            bits::presses(cx)
                .child(div().min_w_0().child(bits::note(
                    id("index-attention", root),
                    "Some files were left out, or could not be read in full.",
                    Role::Note,
                    cx,
                )))
                .child(what_could_not_be_read(root, cx)),
        );
    }
    part.into_any_element()
}

/// The one name the report has, wherever it opens from.
pub(super) const REPORT: &str = "What could not be read";

fn what_could_not_be_read(root: &IndexedRoot, cx: &mut Context<Shell>) -> AnyElement {
    let report = root.id.clone();
    design::in_sight(
        design::calm_button(id("scan-report", root), REPORT, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.open_scan_report(&report, window, cx)),
        ),
    )
    .into_any_element()
}

/// The report, where nothing else on the page leads to it.
pub(super) fn report_in_settings(
    root: &IndexedRoot,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let elsewhere = root.status == IndexStatus::Scanning && root.progress.failed > 0
        || root.status != IndexStatus::Scanning && has_gaps(root);
    (!elsewhere).then(|| what_could_not_be_read(root, cx))
}

fn read_again(root: &IndexedRoot, cx: &mut Context<Shell>) -> AnyElement {
    let root_id = root.id.clone();
    design::in_sight(
        design::calm_button(id("refresh-index", root), "Read again", cx)
            .icon(IconName::RefreshCw)
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.index_command(
                    IndexCommand::Refresh {
                        root_id: root_id.clone(),
                    },
                    cx,
                );
            })),
    )
    .into_any_element()
}

/// Reading again by hand, where the page does not already ask for it. While
/// the folder is being read there is nothing to start.
pub(super) fn read_again_in_settings(
    root: &IndexedRoot,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    (root.status != IndexStatus::Scanning && cut_short(root).is_none())
        .then(|| read_again(root, cx))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Page, root, told};
    use super::*;
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    /// A folder that was stopped, read again by hand since, and is whole now.
    fn stopped_once() -> IndexedRoot {
        let mut folder = root();
        folder.issues.clear();
        folder.progress.indexed = 300;
        folder.auto_refresh = false;
        folder
    }

    /// Regression: only the closed settings said that updates were off.
    #[gpui_kit::test]
    fn paused_updates_are_said_on_the_line_and_the_page_and_resume_with_one_press(
        cx: &mut TestAppContext,
    ) {
        for (area, scale) in [
            ((640., 420.), 100),
            ((2560., 1440.), 100),
            ((640., 420.), 200),
        ] {
            let page = Page::open(vec![stopped_once()], area, scale, cx);
            page.see(cx, |window| {
                assert_eq!(
                    told(window, "index-capture-status-chosen").1,
                    "Read, 300 files. Updates are paused"
                );
            });
            page.press("browse-index-chosen", cx);
            page.see(cx, |window| {
                assert!(window.try_find("automatic-index-chosen").is_none());
                let (role, words) = told(window, "index-paused-chosen");
                assert_eq!(role, Role::Status);
                assert!(
                    words.contains("a change in a file is not noticed"),
                    "{words}"
                );
                let press = window.find("resume-index-chosen").bounds();
                let panel = window.find("file-index-panel").bounds();
                assert!(press.left() >= panel.left() && press.right() <= panel.right());
            });
            page.asked();
            page.press("resume-index-chosen", cx);
            assert_eq!(
                page.asked(),
                [IndexCommand::SetAutoRefresh {
                    root_id: "chosen".into(),
                    enabled: true
                }]
            );
            let mut resumed = stopped_once();
            resumed.auto_refresh = true;
            page.tell(IndexEvent::Roots(vec![resumed]), cx);
            page.see(cx, |window| {
                assert!(window.try_find("index-paused-chosen").is_none());
                assert_eq!(told(window, "index-folder-status").1, "Read, 300 files");
            });
        }
    }

    /// Regression: a person who pressed Stop was told to look for the folder.
    #[gpui_kit::test]
    fn the_advice_fits_why_reading_ended(cx: &mut TestAppContext) {
        for (status, role, looks_for_it) in [
            (IndexStatus::Cancelled, Role::Note, false),
            (IndexStatus::Interrupted, Role::Note, false),
            (IndexStatus::Failed, Role::Alert, true),
        ] {
            let mut folder = stopped_once();
            folder.status = status;
            let page = Page::open(vec![folder], (1280., 1000.), 100, cx);
            page.press("browse-index-chosen", cx);
            page.see(cx, |window| {
                let (said, words) = told(window, "index-recovery-chosen");
                assert_eq!(said, role, "{words}");
                assert_eq!(
                    words.contains("Check that the folder is there"),
                    looks_for_it
                );
                assert!(words.to_lowercase().contains("read it again"), "{words}");
                assert!(window.try_find("refresh-index-chosen").is_some());
                assert!(window.try_find("resume-index-chosen").is_some());
            });
        }
    }
}
