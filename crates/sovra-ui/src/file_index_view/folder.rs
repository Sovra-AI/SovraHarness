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

/// Reading ended before it was through, and only a person can start it again.
fn cut_short(root: &IndexedRoot) -> bool {
    matches!(
        root.status,
        IndexStatus::Failed | IndexStatus::Interrupted | IndexStatus::Cancelled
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
        return part.child(live::reading_panel(root, cx)).into_any_element();
    }
    let (words, _) = words::reading(&shell.file_index.state, root);
    let mut part = part
        .child(bits::progress("index-folder-status", words, cx))
        .children(live::found_summary(root, cx))
        .children(
            words::last_reading(root)
                .map(|last| bits::note("index-last-reading", last, Role::Note, cx)),
        );
    if cut_short(root) {
        part = part.child(
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .p(t.space.small)
                .rounded(t.radius.card)
                .bg(t.board.failed_soft)
                .child(bits::note(
                    id("index-recovery", root),
                    "What was read before can still be found, but it may be older than your files. Check that the folder is there and can be opened, and read it again.",
                    Role::Alert,
                    cx,
                ))
                .child(read_again(root, cx)),
        );
    }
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
    (root.status != IndexStatus::Scanning && !cut_short(root)).then(|| read_again(root, cx))
}
