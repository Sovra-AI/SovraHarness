//! The folders a person let Sovra read, one line each, with the search in their
//! files over them and the saved answers under them.

use super::*;
use crate::projects_view::parts::{self, Line, Told};
use gpui_kit::component::{Sizable as _, progress::Progress};
use gpui_kit::{AnyElement, Role, SharedString};
use sovra_core::file_index::{IndexPassage, live::ScanPicture, passage_wording};

/// What happens when folders are added, before there are any.
const FIRST: &str = "Choose folders, and Sovra reads the files in them so that you can search them and ask about them. Reading happens on this computer, and your files stay where they are.";
/// What is good to know for as long as there are some.
const KNOWN: &str = "Sovra reads these folders on this computer, and your files stay where they are. When you ask about them in chat, what answers your question is sent to the AI you chose.";
const FIRST_CHAT: &str =
    "When you ask about them in chat, what answers your question is sent to the AI you chose.";

/// `alone` while nothing is open. Otherwise what there is to say stands over
/// what is open, because that can have the place of the list.
pub(super) fn render(shell: &Shell, alone: bool, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let some = !shell.file_index.state.roots.is_empty();
    v_flex()
        .id("index-folder-list")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .child(top(shell, alone, cx))
        .children(some.then(|| search(shell, cx)))
        .children(some.then(|| folders(shell, cx)))
        .children(answers::list(shell, cx))
        .into_any_element()
}

/// What has just happened, and what went wrong.
pub(super) fn news(shell: &Shell, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let view = &shell.file_index;
    let said = view
        .said
        .clone()
        .map(|said| bits::progress("index-said", said, cx));
    let notice = view.state.notice.clone().map(|notice| {
        let close = design::text_button("index-notice-close", "Close this message", cx).on_click(
            cx.listener(|shell, _, _, cx| {
                shell.file_index.state.notice = None;
                cx.notify();
            }),
        );
        parts::problem(
            "index-notice",
            notice,
            Some(design::in_sight(close).into_any_element()),
            cx,
        )
    });
    said.into_iter().chain(notice).collect()
}

/// What this is, the one thing to press, and what came of pressing it.
fn top(shell: &Shell, alone: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let view = &shell.file_index;
    let some = !view.state.roots.is_empty();
    let add = design::in_sight(
        design::primary_button("index-folder", "Add folders", cx)
            .icon(IconName::FolderOpen)
            .on_click(cx.listener(|shell, _, window, cx| shell.choose_index_folder(window, cx))),
    );
    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(parts::caption(
            "index-folders-about",
            if some { KNOWN } else { FIRST },
            cx,
        ))
        .child(add)
        .children((!some).then(|| parts::caption("index-folders-chat", FIRST_CHAT, cx)))
        .children(alone.then(|| news(shell, cx)).into_iter().flatten())
        .children(selection::render(shell, cx))
        .children(some.then(|| {
            bits::note(
                "index-capture-summary",
                view.state.capture_summary(),
                Role::Status,
                cx,
            )
        }))
}

fn search(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let state = &shell.file_index.state;
    let active = state.searching || state.search_completed;
    let clear = active.then(|| {
        design::text_button("index-search-clear", "Clear", cx)
            .accessibility_label("Clear the search in files")
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.file_index.state.forget_search();
                shell
                    .file_index
                    .search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            }))
            .into_any_element()
    });
    let part = parts::part(
        "index-search",
        "index-search-title",
        "Search in files",
        clear,
        cx,
    )
    .child(
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .px(t.space.small)
            .child(
                div().flex_1().min_w(t.board.name_least).child(
                    Input::new(&shell.file_index.search)
                        .id("index-search-input")
                        .aria_label("Words to find in your files"),
                ),
            )
            .child(design::in_sight(
                design::resting(
                    design::calm_button(
                        "search-index",
                        if state.searching {
                            "Searching…"
                        } else {
                            "Search"
                        },
                        cx,
                    )
                    .accessibility_label("Search in files"),
                    state.searching,
                    cx,
                )
                .on_click(cx.listener(|shell, _, _, cx| shell.search_index(cx))),
            )),
    );
    if !active {
        return part;
    }
    let found = if state.searching {
        "Looking in your files…".to_owned()
    } else {
        match state.passages.len() {
            0 => "Nothing in your files has these words. Try fewer words, or other ones. A folder that is still being read may have them later.".to_owned(),
            1 => "Found in 1 place.".to_owned(),
            count => format!("Found in {count} places."),
        }
    };
    part.child(
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .px(t.space.small)
            .pt(t.space.compact)
            .child(bits::progress("index-search-result", found, cx))
            .children(
                state
                    .search_notice
                    .clone()
                    .map(|notice| bits::note("index-search-notice", notice, Role::Note, cx)),
            )
            .children(
                state
                    .passages
                    .iter()
                    .filter(|_| state.search_completed)
                    .enumerate()
                    .map(|(index, passage)| result(shell, index, passage, cx)),
            ),
    )
}

/// One place where the words were found: the file, its wording there, and a way
/// to keep that.
fn result(
    shell: &Shell,
    index: usize,
    passage: &IndexPassage,
    cx: &mut Context<Shell>,
) -> AnyElement {
    const SHOWN: usize = 800;
    let t = design::tokens(cx);
    let file = format!(
        "{} · {}",
        passage.path,
        words::lines(passage.start_line, passage.end_line)
    );
    let wording: String = passage_wording(&passage.text).chars().take(SHOWN).collect();
    v_flex()
        .id(("index-search-passage", index))
        .test_support()
        .role(Role::Group)
        .aria_label(file.clone())
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.compact)
        .p(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(bits::note(
            ("index-search-passage-path", index),
            file,
            Role::Note,
            cx,
        ))
        .child(
            div()
                .id(("index-search-passage-text", index))
                .test_support()
                .role(Role::Note)
                .aria_label(wording.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(wording)),
        )
        .children(
            passage
                .note
                .clone()
                .map(|note| bits::note(("index-search-passage-note", index), note, Role::Note, cx)),
        )
        .child(answers::save(
            shell,
            ("save-dated-answer", index).into(),
            &passage.reference,
            cx,
        ))
        .into_any_element()
}

fn folders(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let state = &shell.file_index.state;
    let all = design::text_button("browse-all-indexed-files", "See every file", cx)
        .toggled(browser::is_open(shell) && shell.file_index.browser.root().is_none())
        .on_click(cx.listener(|shell, _, window, cx| {
            shell.browse_index_folder(None, window, cx);
        }));
    // What is being read stands first: that is what a person looks for.
    let (reading, rest): (Vec<_>, Vec<_>) = state
        .roots
        .iter()
        .enumerate()
        .partition(|(_, root)| root.status == IndexStatus::Scanning);
    parts::part(
        "index-folders",
        "index-folders-title",
        "Your folders",
        Some(design::in_sight(all).into_any_element()),
        cx,
    )
    .children(
        reading
            .into_iter()
            .chain(rest)
            .map(|(index, root)| folder_line(shell, index, root, cx)),
    )
}

fn folder_line(
    shell: &Shell,
    index: usize,
    root: &IndexedRoot,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let here = opened::folder(shell) == Some(root.id.as_str());
    let leaving = shell.file_index.pending_removal.contains(&root.id);
    let (reading, state) = if leaving {
        ("Being forgotten…".to_owned(), parts::State::Fine)
    } else {
        words::reading(&shell.file_index.state, root)
    };
    let name = words::folder_name(&root.path);
    let place = words::folder_place(&root.path);
    let (detail, spoken) = if place.is_empty() {
        (reading.clone(), format!("{name}. {reading}"))
    } else {
        (
            format!("{reading} · {place}"),
            format!("{name}, in {place}. {reading}"),
        )
    };
    let open = root.id.clone();
    let line = parts::line(
        SharedString::from(format!("browse-index-{}", root.id)),
        spoken,
        Line {
            icon: IconName::Folder,
            state,
            name: name.clone().into(),
            detail: detail.into(),
            told: Some(Told {
                id: SharedString::from(format!("index-capture-status-{}", root.id)).into(),
                role: Role::Status,
                words: reading.into(),
            }),
        },
        here,
        cx,
    )
    .on_click(cx.listener(move |shell, _, window, cx| {
        shell.browse_index_folder(Some(open.clone()), window, cx);
    }));
    // The open folder shows its own progress, with its own way to stop.
    let live = root.status == IndexStatus::Scanning && !here && !leaving;
    v_flex()
        .id(("index-folder-card", index))
        .test_support()
        .w_full()
        .min_w_0()
        .child(
            parts::row(cx)
                .child(design::in_sight(line))
                .children(live.then(|| live::stop(root, cx))),
        )
        .children(live.then(|| {
            let picture = ScanPicture::of(&root.progress);
            div()
                .w_full()
                .min_w_0()
                .px(t.space.small)
                .pb(t.space.compact)
                .child(
                    Progress::new(SharedString::from(format!("index-live-bar-{}", root.id)))
                        .small()
                        .accessibility_label(format!("{name}: {}", picture.count_line))
                        .loading(picture.percent.is_none())
                        .value(picture.percent.unwrap_or_default()),
                )
        }))
        .into_any_element()
}
