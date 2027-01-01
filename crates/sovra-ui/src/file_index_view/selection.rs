//! Several folders added at once: what was added, what was not, and why.

use super::*;
use gpui_kit::{AnyElement, Role};
use sovra_core::file_index::FolderAddition;

impl Shell {
    pub(super) fn add_index_folders(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        // What came of it stands at the top of the list.
        opened::close(self);
        self.select_tab(NavTab::Knowledge, cx);
        self.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
        self.file_index.state.folder_addition = None;
        self.file_index.state.notice = None;
        self.file_index.said = Some(
            match paths.as_slice() {
                [path] => format!("Adding {}…", words::folder_name(path)),
                paths => format!("Adding {} folders…", paths.len()),
            }
            .into(),
        );
        self.index_command(IndexCommand::AddRoots { paths }, cx);
    }
}

fn folders(count: usize) -> String {
    format!("{count} {}", if count == 1 { "folder" } else { "folders" })
}

/// What was added and what was not, in one sentence.
fn what_came_of_it(result: &FolderAddition) -> String {
    let names = result
        .added
        .iter()
        .map(|path| words::folder_name(path))
        .collect::<Vec<_>>()
        .join(", ");
    let added = match result.added.len() {
        0 => "No folder was added.".to_owned(),
        count => format!(
            "{} added: {names}. Sovra reads {} in the background.",
            folders(count),
            if count == 1 { "it" } else { "them" }
        ),
    };
    match result.failed.len() {
        0 => added,
        count => format!("{added} {} could not be added:", folders(count)),
    }
}

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let result = shell.file_index.state.folder_addition.as_ref()?;
    let t = design::tokens(cx);
    let failed = !result.failed.is_empty();
    let mut summary = v_flex()
        .id("index-folder-addition")
        .test_support()
        .role(Role::Group)
        .aria_label("What was added")
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .p(t.space.small)
        .rounded(t.radius.card)
        .bg(if failed {
            t.board.failed_soft
        } else {
            t.subtle
        })
        .child(bits::progress(
            "index-folder-added",
            what_came_of_it(result),
            cx,
        ));
    for (index, failure) in result.failed.iter().enumerate() {
        let path = failure.path.display().to_string();
        summary = summary.child(
            v_flex()
                .id(("index-folder-add-failure", index))
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .child(
                    div()
                        .id(("index-folder-add-path", index))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(path)
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::Body, cx)
                        .child(words::folder_name(&failure.path)),
                )
                .child(bits::note(
                    ("index-folder-add-reason", index),
                    failure.reason.clone(),
                    Role::Alert,
                    cx,
                )),
        );
    }
    let mut actions = bits::presses(cx);
    if failed {
        let paths: Vec<_> = result
            .failed
            .iter()
            .map(|failure| failure.path.clone())
            .collect();
        summary = summary.child(bits::note(
            "index-folder-add-next",
            "Check that the folder is still there and that you can open it yourself. Then try again.",
            Role::Note,
            cx,
        ));
        actions = actions.child(design::in_sight(
            design::calm_button("index-retry-folders", "Try again", cx)
                .accessibility_label("Try to add these folders again")
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.add_index_folders(paths.clone(), cx)),
                ),
        ));
    }
    let close = design::text_button("index-dismiss-addition", "Close this message", cx).on_click(
        cx.listener(|shell, _, _, cx| {
            shell.file_index.state.folder_addition = None;
            cx.notify();
        }),
    );
    Some(
        summary
            .child(actions.child(design::in_sight(close)))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::told;
    use super::*;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px, size};
    use sovra_core::file_index::{FolderAddFailure, IndexEvent};

    #[gpui_kit::test]
    fn selection_errors_fit_each_layout_and_retry_only_failed_paths(cx: &mut TestAppContext) {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let (client, commands, _events) = sovra_runtime::Client::loopback();
                cx.update(|cx| {
                    crate::init(client, cx);
                    Theme::change(mode, None, cx);
                    design::set_interface_scale(
                        sovra_core::models::InterfaceScale::from_percent(scale),
                        cx,
                    );
                });
                let failed: std::path::PathBuf =
                    format!("/chosen/{}/notes", "long folder name ".repeat(20)).into();
                let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                    let view = cx.new(|cx| {
                        let mut shell = Shell::new(0, window, cx);
                        shell.select_tab(NavTab::Knowledge, cx);
                        shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
                        shell
                            .file_index
                            .apply(&IndexEvent::FoldersAdded(FolderAddition {
                                added: vec!["/chosen/ready".into()],
                                failed: vec![FolderAddFailure {
                                    path: failed.clone(),
                                    reason:
                                        "The folder is unavailable. Reconnect its drive and retry."
                                            .into(),
                                }],
                            }));
                        shell
                    });
                    Root::new(view, window, cx)
                });
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let (role, words) = told(window, "index-folder-added");
                    assert_eq!(role, Role::Status);
                    assert_eq!(
                        words,
                        "1 folder added: ready. Sovra reads it in the background. 1 folder could not be added:"
                    );
                    let (role, why) = told(window, ("index-folder-add-reason", 0usize));
                    assert_eq!(role, Role::Alert);
                    assert!(why.starts_with("The folder is unavailable."), "{why}");
                    let failure = window.find(("index-folder-add-failure", 0usize)).bounds();
                    assert!(
                        failure.left() >= px(0.) && failure.right() <= px(width),
                        "{width}@{scale}: {failure:?}"
                    );
                    for _ in 0..100 {
                        let control = window.find("index-retry-folders");
                        let viewport = window.find("sovra-knowledge-view").bounds();
                        if control.visible()
                            && control.bounds().top() > viewport.top()
                            && control.bounds().bottom() < viewport.bottom()
                        {
                            break;
                        }
                        let delta = if control.bounds().top() <= viewport.top() {
                            50.
                        } else {
                            -50.
                        };
                        window.scroll(
                            "sovra-knowledge-view",
                            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(delta))),
                            cx,
                        );
                        window.render_frame(cx);
                    }
                    let control = window.find("index-retry-folders");
                    assert!(control.visible());
                    assert!(control.bounds().right() <= px(width));
                    assert!(control.bounds().bottom() < px(height));
                    window.click("index-retry-folders", cx);
                    window.render_frame(cx);
                    assert_eq!(
                        told(window, "index-said"),
                        (Role::Status, "Adding notes…".into())
                    );
                })
                .unwrap();
                let submitted: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
                    .filter_map(|command| {
                        if let Command::FileIndex(IndexCommand::AddRoots { paths }) = command {
                            Some(paths)
                        } else {
                            None
                        }
                    })
                    .collect();
                assert_eq!(submitted, vec![vec![failed]]);
            }
        }
    }
}
