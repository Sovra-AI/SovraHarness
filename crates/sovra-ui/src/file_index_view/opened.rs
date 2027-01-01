//! The one thing that is open beside the list, or in its place where there is
//! no room for both: a folder, every file, or a saved answer.

use super::*;
use crate::knowledge_view::KnowledgePlace;
use crate::projects_view::parts;
use gpui_kit::{AnyElement, Role};

/// The folder that is open, if one is. What could not be read in it is a page
/// of that folder.
pub(super) fn folder(shell: &Shell) -> Option<&str> {
    report::active_root(shell).or_else(|| {
        browser::is_open(shell)
            .then(|| shell.file_index.browser.root())
            .flatten()
    })
}

fn any(shell: &Shell) -> bool {
    folder(shell).is_some() || browser::is_open(shell) || answers::opened(shell).is_some()
}

/// Something is about to open. How far down the list was is kept for the way
/// back to it.
pub(super) fn arrive(shell: &mut Shell) {
    if shell.knowledge.shows(KnowledgePlace::Folders) && !any(shell) {
        shell.file_index.list_at = shell.knowledge_scroll.offset();
    }
}

/// What was open is closed: the list is where it was left.
pub(super) fn leave(shell: &mut Shell) {
    if shell.knowledge.shows(KnowledgePlace::Folders) {
        shell.knowledge_scroll.set_offset(shell.file_index.list_at);
    }
}

/// Nothing is open any more, and the page stays where it is.
pub(super) fn close(shell: &mut Shell) {
    browser::close(shell);
    report::close(shell);
    shell.file_index.answers.close();
}

pub(super) fn render(shell: &Shell, narrow: bool, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if let Some(answer) = answers::opened(shell) {
        return Some(answers::render(shell, answer, narrow, cx));
    }
    let root = folder(shell).and_then(|id| {
        shell
            .file_index
            .state
            .roots
            .iter()
            .find(|root| root.id == id)
    });
    if report::active_root(shell).is_some() {
        return root.map(|root| report::render(shell, root, cx));
    }
    if !browser::is_open(shell) {
        return None;
    }
    if browser::selected(shell).is_some() {
        return Some(browser::render(shell, cx));
    }
    Some(match root {
        Some(root) => folder::render(shell, root, narrow, cx),
        None => every_file(shell, narrow, cx),
    })
}

/// The files of all folders together.
fn every_file(shell: &Shell, narrow: bool, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    v_flex()
        .id("index-every-file")
        .test_support()
        .role(Role::Group)
        .aria_label("Every file")
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(parts::panel_head(
            browser::leave(narrow, cx),
            "index-open-title",
            "Every file",
            Vec::new(),
            cx,
        ))
        .child(browser::render(shell, cx))
        .into_any_element()
}
