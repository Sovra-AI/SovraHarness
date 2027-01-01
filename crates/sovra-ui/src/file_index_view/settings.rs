//! What can be changed about one folder. Everything opens right under the press
//! that opens it.

use super::*;
use crate::projects_view::parts;
use folder::id;
use gpui_kit::component::button::Button;
use gpui_kit::{AnyElement, Div, Role, SharedString};
use sovra_core::file_index::{
    DocumentBudget,
    semantic::{FolderSearchHelper, embedding_targets},
};

/// The services shown before a person has to look for one by name.
const SERVICES: usize = 20;

pub(super) fn render(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let open = shell.file_index.detailed_roots.contains(&root.id);
    let toggled = root.id.clone();
    let fold = h_flex().child(design::in_sight(
        bits::fold(
            id("index-details", root),
            "Settings for this folder",
            open,
            cx,
        )
        .on_click(cx.listener(move |shell, _, _, cx| {
            let view = &mut shell.file_index;
            if !view.detailed_roots.remove(&toggled) {
                view.detailed_roots.insert(toggled.clone());
            }
            view.removing = None;
            view.semantic_root = None;
            cx.notify();
        })),
    ));
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(fold)
        .children(open.then(|| {
            v_flex()
                .id("index-folder-settings")
                .test_support()
                .role(Role::Group)
                .aria_label("Settings for this folder")
                .w_full()
                .min_w_0()
                .gap(t.space.large)
                .p(t.space.small)
                .child(keeping_up(shell, root, cx))
                .child(what_to_read(shell, root, cx))
                .child(by_meaning(shell, root, cx))
                .child(learning(shell, root, cx))
                .child(stop_using(shell, root, cx))
        }))
        .into_any_element()
}

fn group(title_id: &'static str, title: &'static str, cx: &Context<Shell>) -> Div {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(parts::section_title(title_id, title, cx))
}

fn keeping_up(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> Div {
    let monitor = shell.file_index.state.monitors.get(&root.id);
    let mode = monitor.map(|status| status.mode);
    let on = root.auto_refresh && mode != Some(MonitorMode::Paused);
    let root_id = root.id.clone();
    group("index-settings-updates", "Keeping it up to date", cx)
        .child(
            Checkbox::new(id("automatic-index", root))
                .cursor_pointer()
                .max_w_full()
                .label("Keep up to date by itself")
                .checked(on)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.index_command(
                        IndexCommand::SetAutoRefresh {
                            root_id: root_id.clone(),
                            enabled: !on,
                        },
                        cx,
                    );
                })),
        )
        .child(bits::note(
            "index-updates-words",
            words::updates(root, mode),
            Role::Note,
            cx,
        ))
        .children(
            monitor
                .and_then(|status| status.detail.clone())
                .map(|detail| bits::note("index-updates-detail", detail, Role::Note, cx)),
        )
        .children(folder::read_again_in_settings(root, cx))
        .children(folder::report_in_settings(root, cx))
}

fn what_to_read(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> Div {
    let t = design::tokens(cx);
    let pending = shell.file_index.options.get(&root.id).copied();
    let options = pending.unwrap_or(root.scan_options);
    let (hidden, generated) = (root.id.clone(), root.id.clone());
    group("index-settings-read", "What to read", cx)
        .child(
            Checkbox::new(id("index-hidden", root))
                .cursor_pointer()
                .max_w_full()
                .label("Hidden files and folders")
                .checked(options.include_hidden)
                .on_click(cx.listener(move |shell, checked, _, cx| {
                    shell.change_index_options(
                        &hidden,
                        |options| options.include_hidden = *checked,
                        cx,
                    );
                })),
        )
        .child(
            Checkbox::new(id("index-generated", root))
                .cursor_pointer()
                .max_w_full()
                .label("Folders that programs make for themselves")
                .checked(options.include_generated)
                .on_click(cx.listener(move |shell, checked, _, cx| {
                    shell.change_index_options(
                        &generated,
                        |options| options.include_generated = *checked,
                        cx,
                    );
                })),
        )
        .child(bits::note(
            "index-read-words",
            "Hidden files can hold private settings of your programs. Folders that programs make are ones such as build, target and node_modules. What you leave out can no longer be searched; its history is kept. Folders for passwords and sign-in keys are never read.",
            Role::Note,
            cx,
        ))
        .child(
            div()
                .id("index-documents-title")
                .test_support()
                .role(Role::Heading)
                .aria_label("How large a document may be")
                .pt(t.space.compact)
                .sovra_text(TextRole::Detail, cx)
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child("How large a document may be"),
        )
        .child(
            bits::presses(cx).children(DocumentBudget::ALL.into_iter().enumerate().map(
                |(index, budget)| {
                    let root_id = root.id.clone();
                    design::in_sight(
                        bits::choice(
                            SharedString::from(format!("index-documents-{index}-{}", root.id)),
                            budget.label(),
                            options.documents == budget,
                            cx,
                        )
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.change_index_options(
                                &root_id,
                                |options| options.documents = budget,
                                cx,
                            );
                        })),
                    )
                },
            )),
        )
        .child(bits::note(
            "index-documents-words",
            format!(
                "{} While it reads one, Sovra can need several times that much memory. Plain text is read at any size. The folder is read again after a change here.",
                options.documents.details()
            ),
            Role::Note,
            cx,
        ))
        .children(
            pending
                .is_some()
                .then(|| bits::progress("index-options-saving", "Saving your choice…", cx)),
        )
}

fn by_meaning(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> Div {
    let state = &shell.file_index.state;
    let on = state
        .semantic
        .iter()
        .find(|status| status.setting.root_id == root.id);
    let choosing = shell.file_index.semantic_root.as_deref() == Some(root.id.as_str());
    let (choose, off) = (root.id.clone(), root.id.clone());
    let about = match on {
        None => "Off. A search finds the words you type, and the files that have them.".to_owned(),
        Some(status) => format!(
            "On, with {}. {} of {} parts are ready.",
            status.setting.target.label(),
            sovra_core::file_index::ontology::group_digits(status.embedded),
            sovra_core::file_index::ontology::group_digits(status.total),
        ),
    };
    group("index-settings-meaning", "Search by meaning", cx)
        .child(bits::note("index-meaning-words", about, Role::Status, cx))
        .children(
            on.and_then(|status| status.message.clone())
                .map(|message| parts::problem("index-meaning-problem", message, None, cx)),
        )
        .child(
            bits::presses(cx)
                .child(design::in_sight(
                    bits::fold(
                        id("choose-semantic", root),
                        if on.is_some() {
                            "Use another helper"
                        } else {
                            "Find files by meaning"
                        },
                        choosing,
                        cx,
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.file_index.semantic_root = (!choosing).then(|| choose.clone());
                        cx.notify();
                    })),
                ))
                .children(on.map(|_| {
                    design::in_sight(
                        design::text_button(
                            id("disable-semantic", root),
                            "Turn off search by meaning",
                            cx,
                        )
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.index_command(
                                IndexCommand::ConfigureSemantic {
                                    root_id: off.clone(),
                                    target: None,
                                },
                                cx,
                            );
                        })),
                    )
                })),
        )
        .children(choosing.then(|| chooser(shell, root, cx)))
}

/// Pressing the button makes `helper` the one that searches this folder.
fn picks(
    button: Button,
    root: &IndexedRoot,
    helper: FolderSearchHelper,
    cx: &Context<Shell>,
) -> Button {
    let root_id = root.id.clone();
    button.on_click(cx.listener(move |shell, _, _, cx| {
        shell.index_command(
            IndexCommand::ConfigureSemantic {
                root_id: root_id.clone(),
                target: Some(helper.clone()),
            },
            cx,
        );
        shell.file_index.semantic_root = None;
    }))
}

/// Which helper searches by meaning, and where what it needs goes.
fn chooser(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let candidates = embedding_targets(
        &shell.models().read(cx).state,
        shell.file_index.embedding_search.read(cx).value().as_ref(),
    );
    let mut chooser = v_flex()
        .id("semantic-chooser")
        .test_support()
        .role(Role::Group)
        .aria_label("Choose a search helper")
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .p(t.space.small)
        .rounded(t.radius.card)
        .bg(t.subtle)
        .child(parts::caption(
            "semantic-about",
            "A search by meaning also finds a file that uses other words than you do. A service needs the wording of this folder’s files for it, and what you search for: both are sent to the address shown under it, for files you add later too, and it may ask money for that.",
            cx,
        ));
    if let Some(model) = shell.file_index.state.built_in_search_helper.clone() {
        let button = design::calm_button("folder-enable-built-in", "Use on this computer", cx);
        chooser = chooser.child(crate::widgets::model_destination::built_in_choice(
            "folder-semantic-built-in".into(),
            picks(button, root, FolderSearchHelper::BuiltIn { model }, cx),
            cx,
        ));
    }
    chooser = chooser.child(
        Input::new(&shell.file_index.embedding_search)
            .id("semantic-filter")
            .aria_label("Find a search helper by name"),
    );
    if candidates.is_empty() {
        chooser = chooser.child(bits::note(
            "semantic-none",
            "No service fits. Open Models to add one that is made for search: refresh OpenRouter, open such a model you have in Ollama, or add one by its name to another connection.",
            Role::Note,
            cx,
        ));
    }
    for (index, target) in candidates.iter().take(SERVICES).enumerate() {
        let button = design::calm_button(("enable-semantic", index), "Use for this folder", cx)
            .accessibility_label(format!("Use {} for this folder", target.key.model_id));
        chooser = chooser.child(crate::widgets::model_destination::choice(
            target,
            SharedString::from(format!("semantic-destination-{index}")),
            picks(button, root, target.clone().into(), cx),
            cx,
        ));
    }
    if candidates.len() > SERVICES {
        chooser = chooser.child(bits::note(
            "semantic-more",
            format!("These are the first {SERVICES}. Type part of a name to find another."),
            Role::Note,
            cx,
        ));
    }
    chooser
        .children((!candidates.is_empty()).then(|| {
            bits::note(
                "semantic-kinds",
                "Nothing is downloaded by itself. Choose a model that takes plain text: one that needs a special word before each text does not work here yet.",
                Role::Note,
                cx,
            )
        }))
        .child(h_flex().child(design::in_sight(
            design::text_button("cancel-semantic-choice", "Cancel", cx).on_click(cx.listener(
                |shell, _, _, cx| {
                    shell.file_index.semantic_root = None;
                    cx.notify();
                },
            )),
        )))
        .into_any_element()
}

fn learning(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> Div {
    let marked = shell
        .file_index
        .train_marks
        .get(&root.id)
        .copied()
        .unwrap_or(root.train_ok);
    let root_id = root.id.clone();
    group("index-settings-learning", "Learning", cx)
        .child(
            crate::widgets::train_mark::checkbox(id("index-train-ok", root), marked).on_click(
                cx.listener(move |shell, checked, _, cx| {
                    shell
                        .file_index
                        .train_marks
                        .insert(root_id.clone(), *checked);
                    shell.index_command(
                        IndexCommand::SetTrainOk {
                            root_id: root_id.clone(),
                            enabled: *checked,
                        },
                        cx,
                    );
                }),
            ),
        )
        .child(bits::note(
            "index-train-words",
            "When you teach an AI model of your own on Training, it may learn from the files in this folder as they are then.",
            Role::Note,
            cx,
        ))
}

fn stop_using(shell: &Shell, root: &IndexedRoot, cx: &mut Context<Shell>) -> Div {
    let asking = shell.file_index.removing.as_deref() == Some(root.id.as_str());
    let (ask, stop) = (root.id.clone(), root.id.clone());
    let group = group("index-settings-stop", "Stop using this folder", cx);
    if !asking {
        return group.child(design::in_sight(
            design::calm_button(id("remove-index", root), "Stop using this folder", cx).on_click(
                cx.listener(move |shell, _, _, cx| {
                    shell.file_index.removing = Some(ask.clone());
                    cx.notify();
                }),
            ),
        ));
    }
    group
        .child(bits::progress(
            "index-remove-ask",
            format!(
                "Stop using {}? Your files are not touched: they stay where they are. Sovra forgets what it read from them, and the answers you saved from this folder. What you decided about its connections stays on this computer, but cannot be seen any more, also if you add the folder again.",
                words::folder_name(&root.path)
            ),
            cx,
        ))
        .child(
            bits::presses(cx)
                .child(design::in_sight(
                    design::calm_button(id("confirm-remove-index", root), "Stop using it", cx)
                        .accessibility_label("Stop using this folder")
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.file_index.removing = None;
                            shell.file_index.pending_removal.insert(stop.clone());
                            shell.index_command(
                                IndexCommand::Remove {
                                    root_id: stop.clone(),
                                },
                                cx,
                            );
                        })),
                ))
                .child(design::in_sight(
                    design::text_button(id("keep-index", root), "Keep it", cx).on_click(
                        cx.listener(|shell, _, _, cx| {
                            shell.file_index.removing = None;
                            cx.notify();
                        }),
                    ),
                )),
        )
}
