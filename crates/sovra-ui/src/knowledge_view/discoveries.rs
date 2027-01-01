//! The **Map** place: the press that opens the whole picture, the links as plain
//! sentences and, folded under them, what is in a person's files, what else
//! Sovra noticed in them, and what it can recognise.
use super::parts::{file_name, finding_words, fold, inside, names};
use super::*;
use crate::file_index_view::knowledge::{folder_of, told};
use crate::projects_view::parts::{self, Line, State};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{AnyElement, Role, SharedString};
use sovra_core::{
    file_index::{
        automatic::{DiscoveredFinding, DiscoveryOverview},
        ontology::group_digits,
    },
    knowledge_analysis::FindingKind,
};

fn count_of(report: &DiscoveryOverview, kind: FindingKind) -> u64 {
    report
        .counts
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(0, |v| v.1)
}

/// "1 file", "1,204 files".
fn counted(count: u64, one: &str, more: &str) -> String {
    format!(
        "{} {}",
        group_digits(count),
        if count == 1 { one } else { more }
    )
}

fn summary(report: &DiscoveryOverview) -> String {
    let files = report.kinds.iter().map(|v| v.1).sum::<u64>();
    let links = count_of(report, FindingKind::Relation);
    let other = report.counts.iter().map(|v| v.1).sum::<u64>() - links;
    format!(
        "{} · {} · {}",
        counted(files, "file", "files"),
        counted(links, "link", "links"),
        counted(other, "other finding", "other findings"),
    )
}

/// How many links between things were found, when the files have been sorted.
pub(super) fn links(shell: &Shell) -> Option<u64> {
    let report = shell.file_index.state.discoveries.as_ref()?.as_ref().ok()?;
    Some(count_of(report, FindingKind::Relation))
}

pub(super) fn place(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let map = &shell.knowledge_map.place;
    let alone = shell.file_index.one_link_alone(map.has_room_beside());
    let page = v_flex()
        .id("knowledge-map-place")
        .test_support()
        .relative()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .child(design::width_probe(cx, |shell: &mut Shell| {
            &mut shell.knowledge_map.place.width
        }));
    if alone {
        return page.child(crate::file_index_view::knowledge::render(shell, cx));
    }
    page.child(whole_picture(cx))
        .child(crate::file_index_view::knowledge::render(shell, cx))
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .child(in_your_files(shell, cx))
                .children(noticed(shell, cx))
                .child(vocabulary::render(shell, cx)),
        )
}

fn whole_picture(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .px(t.space.small)
        .child(design::in_sight(
            design::primary_button("open-knowledge-map", "See the whole map", cx)
                .icon(IconName::Workflow)
                .flex_shrink_0()
                .on_click(cx.listener(|shell, _, _, cx| shell.open_knowledge_map(cx))),
        ))
        .child(
            div()
                .flex_1()
                .min_w(t.layout.filter_width)
                .child(parts::caption(
                    "knowledge-map-about",
                    "Everything Sovra knows in one picture, and what belongs to what.",
                    cx,
                )),
        )
}

/// The numbers and the kinds of what Sovra read.
fn in_your_files(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    const TITLE: &str = "What is in your files";
    let t = design::tokens(cx);
    let open = shell.knowledge_map.place.files_open;
    let report = shell.file_index.state.discoveries.as_ref();
    let aside = match report {
        Some(Ok(report)) if !report.kinds.is_empty() && report.working => {
            format!("{}. Sovra is still reading.", summary(report))
        }
        Some(Ok(report)) if !report.kinds.is_empty() => summary(report),
        Some(Ok(report)) if report.working => "Sovra is reading your folders.".into(),
        Some(Err(_)) => "Sovra could not look through your files just now.".into(),
        Some(Ok(_)) | None if shell.file_index.state.roots.is_empty() => {
            "Add a folder, and Sovra sorts what is in it.".into()
        }
        Some(Ok(_)) => "Nothing was found in your folders.".into(),
        None => "Sovra has not sorted your files yet.".into(),
    };
    let part = v_flex()
        .id("knowledge-auto-overview")
        .test_support()
        .role(Role::Group)
        .aria_label(TITLE)
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(design::in_sight(
            fold(
                "knowledge-auto-open",
                TITLE,
                Some(aside.clone().into()),
                open,
                cx,
            )
            .on_click(cx.listener(|shell, _, _, cx| {
                let place = &mut shell.knowledge_map.place;
                place.files_open = !place.files_open;
                cx.notify();
            })),
        ));
    if !open {
        return part;
    }
    let mut details = inside("knowledge-auto-details", TITLE, cx);
    match report {
        Some(Err(error)) => {
            details = details.child(parts::problem(
                "knowledge-auto-status",
                format!("{error} Sovra tries again by itself."),
                None,
                cx,
            ));
        }
        Some(Ok(report)) if !report.kinds.is_empty() => {
            let mut kinds = report.kinds.clone();
            kinds.sort_by_key(|kind| std::cmp::Reverse(kind.1));
            let kinds = kinds
                .iter()
                .map(|(kind, n)| (kind.count_phrase(*n), None))
                .collect::<Vec<_>>();
            let areas = report
                .areas
                .iter()
                .map(|(area, n)| (area.label().to_owned(), Some(*n)))
                .collect::<Vec<_>>();
            let things = report
                .subjects
                .iter()
                .map(|(kind, n)| (kind.display_name(), Some(*n)))
                .collect::<Vec<_>>();
            details = details
                .child(status(
                    if report.working {
                    "Sovra is still reading your folders, so there is more to come. Everything is read on this computer."
                } else {
                    "Sovra read your folders on this computer and sorted the files."
                    }
                    .into(),
                    cx,
                ))
                .child(names("knowledge-auto-kinds", "Your files are", &kinds, cx));
            if !areas.is_empty() {
                details = details.child(names(
                    "knowledge-auto-areas",
                    "The parts of life they are about",
                    &areas,
                    cx,
                ));
            }
            if !things.is_empty() {
                details = details.child(names(
                    "knowledge-auto-subjects",
                    "What they speak of",
                    &things,
                    cx,
                ));
            }
        }
        Some(Ok(_)) | None => {
            details = details.child(status(aside.into(), cx));
            if shell.file_index.state.roots.is_empty() {
                details = details.child(h_flex().child(design::in_sight(
                    design::text_button("knowledge-auto-add-folder", "Add a folder", cx).on_click(
                        cx.listener(|shell, _, window, cx| {
                            shell.open_knowledge(KnowledgePlace::Folders, cx);
                            shell.choose_index_folder(window, cx);
                        }),
                    ),
                )));
            }
        }
    }
    part.child(details)
}

/// How far Sovra is with the files, read out when it changes.
fn status(words: SharedString, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    design::announced(
        div()
            .id("knowledge-auto-status")
            .test_support()
            .role(Role::Status)
            .aria_label(words.clone()),
    )
    .w_full()
    .min_w_0()
    .whitespace_normal()
    .sovra_text(TextRole::Detail, cx)
    .text_color(t.text_secondary)
    .child(design::paragraph(words))
}

impl Shell {
    /// Shows one kind of finding, from its newest on.
    fn open_findings(&mut self, kind: FindingKind, cx: &mut Context<Self>) {
        let place = &mut self.knowledge_map.place;
        place.earlier.clear();
        place.begins = None;
        self.read_findings(kind, cx);
    }

    /// Reads the page of findings a person is on.
    fn read_findings(&mut self, kind: FindingKind, cx: &mut Context<Self>) {
        self.file_index.discovery_source = None;
        let begins = self.knowledge_map.place.begins;
        let command = self.file_index.state.finding_browser.open(kind, begins);
        self.index_command(command, cx);
    }

    fn close_findings(&mut self, cx: &mut Context<Self>) {
        self.file_index.state.finding_browser.close();
        self.file_index.discovery_source = None;
        cx.notify();
    }
}

/// Everything else Sovra noticed, one kind at a time so the page stays short.
fn noticed(shell: &Shell, cx: &mut Context<Shell>) -> Option<impl IntoElement + use<>> {
    const TITLE: &str = "Other things Sovra noticed";
    let report = shell.file_index.state.discoveries.as_ref()?.as_ref().ok()?;
    if report.counts.is_empty() {
        return None;
    }
    let t = design::tokens(cx);
    let open = shell.knowledge_map.place.noticed_open;
    let kinds = report
        .counts
        .iter()
        .map(|(kind, _)| finding_words(*kind).0)
        .collect::<Vec<_>>()
        .join(" · ");
    let part = v_flex()
        .id("knowledge-auto-findings")
        .test_support()
        .role(Role::Group)
        .aria_label(TITLE)
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(design::in_sight(
            fold(
                "knowledge-auto-noticed",
                TITLE,
                (!open).then(|| kinds.into()),
                open,
                cx,
            )
            .on_click(cx.listener(|shell, _, _, cx| {
                let place = &mut shell.knowledge_map.place;
                place.noticed_open = !place.noticed_open;
                cx.notify();
            })),
        ));
    if !open {
        return Some(part);
    }
    let content = inside("knowledge-auto-noticed-inside", TITLE, cx).gap(t.space.small);
    Some(
        part.child(match shell.file_index.state.finding_browser.kind {
            Some(kind) => content.child(one_kind(shell, kind, cx)),
            None => content.children(report.counts.iter().enumerate().map(
                |(index, (kind, count))| {
                    let kind = *kind;
                    let (name, icon, _) = finding_words(kind);
                    design::in_sight(
                        parts::short(
                            ("knowledge-auto-kind", index),
                            format!("{name}, {}", group_digits(*count)),
                            Line {
                                icon,
                                state: State::Fine,
                                name: name.into(),
                                detail: group_digits(*count).into(),
                                told: None,
                            },
                            false,
                            cx,
                        )
                        .w_full()
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.open_findings(kind, cx);
                        })),
                    )
                },
            )),
        }),
    )
}

/// The findings of one kind, with the way back to the kinds.
fn one_kind(shell: &Shell, kind: FindingKind, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let (name, _, about) = finding_words(kind);
    let mut panel = v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(design::in_sight(
            design::quiet_button(
                "knowledge-auto-back",
                Some(IconName::ChevronLeft),
                "All kinds",
                None,
                cx,
            )
            .mx_0()
            .on_click(cx.listener(|shell, _, _, cx| shell.close_findings(cx))),
        ))
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .child(parts::section_title("knowledge-auto-kind-title", name, cx))
                .child(parts::caption("knowledge-auto-kind-about", about, cx)),
        );
    let page = match &shell.file_index.state.finding_browser.page {
        Some(Ok(page)) => page,
        Some(Err(error)) => {
            return panel
                .child(parts::problem(
                    "knowledge-auto-error",
                    error.to_string(),
                    Some(
                        design::calm_button("knowledge-auto-retry", "Try again", cx)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.read_findings(kind, cx);
                            }))
                            .into_any_element(),
                    ),
                    cx,
                ))
                .into_any_element();
        }
        None => {
            return panel
                .child(told("knowledge-auto-loading", "Looking them up…", cx))
                .into_any_element();
        }
    };
    if page.items.is_empty() {
        panel = panel.child(parts::quiet(
            "knowledge-auto-none",
            "There is nothing of this kind any more.",
            None,
            cx,
        ));
    }
    let found = page
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| one_finding(shell, index, item, cx))
        .collect::<Vec<_>>();
    panel = panel.child(
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .children(found),
    );
    let earlier = !shell.knowledge_map.place.earlier.is_empty();
    let next = page.next;
    if earlier || next.is_some() {
        panel = panel.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .children(earlier.then(|| {
                    design::in_sight(
                        design::calm_button("knowledge-auto-previous", "Previous page", cx)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                let place = &mut shell.knowledge_map.place;
                                if let Some(before) = place.earlier.pop() {
                                    place.begins = before;
                                    shell.read_findings(kind, cx);
                                }
                            })),
                    )
                }))
                .children(next.map(|next| {
                    design::in_sight(
                        design::calm_button("knowledge-auto-next", "Next page", cx).on_click(
                            cx.listener(move |shell, _, _, cx| {
                                let place = &mut shell.knowledge_map.place;
                                let here = place.begins.replace(next);
                                place.earlier.push(here);
                                shell.read_findings(kind, cx);
                            }),
                        ),
                    )
                })),
        );
    }
    panel.into_any_element()
}

/// One finding, the file it comes from and, when asked for, the wording there.
fn one_finding(
    shell: &Shell,
    index: usize,
    item: &DiscoveredFinding,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let reference = item.reference.clone();
    let open = shell.file_index.discovery_source.as_ref() == Some(&reference)
        && shell.file_index.state.browser.preview_reference.as_ref() == Some(&reference);
    let shown = format!("{}, line {}", file_name(&item.path), item.line);
    let folder = SharedString::from(folder_of(
        &shell.file_index.state,
        &item.reference,
        &item.path,
    ));
    let location = if folder.is_empty() {
        shown.clone()
    } else {
        format!("{shown}, in {folder}")
    };
    let read = design::text_button(
        ("knowledge-auto-source", index),
        if open { "Hide" } else { "Read" },
        cx,
    )
    .flex_shrink_0()
    .toggled(open)
    .accessibility_label(if open {
        "Hide the wording".to_owned()
    } else {
        format!("Read the wording in {location}")
    })
    .on_click(cx.listener(move |shell, _, _, cx| {
        if open {
            shell.file_index.discovery_source = None;
            cx.notify();
        } else {
            shell.file_index.discovery_source = Some(reference.clone());
            let command = shell.file_index.state.browser.preview(reference.clone());
            shell.index_command(command, cx);
        }
    }));
    v_flex()
        .id(("knowledge-auto-finding-card", index))
        .test_support()
        .role(Role::Group)
        .aria_label(item.detail.clone())
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id(("knowledge-auto-detail", index))
                                .test_support()
                                .role(Role::Note)
                                .aria_label(item.detail.clone())
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(design::paragraph(item.detail.clone())),
                        )
                        .child(
                            h_flex()
                                .id(("knowledge-auto-location", index))
                                .test_support()
                                .role(Role::Note)
                                .aria_label(location.clone())
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .gap_x(t.space.small)
                                .sovra_text(TextRole::Detail, cx)
                                .text_color(t.text_secondary)
                                .child(div().max_w_full().min_w_0().truncate().child(shown))
                                .when(!folder.is_empty(), |row| {
                                    row.child(folder_line(index, folder, cx))
                                }),
                        ),
                )
                .child(design::in_sight(read)),
        )
        .children(open.then(|| wording(shell, index, &item.reference, &location, cx)))
}

/// The folder of a finding, beside the name of the file or, where there is no
/// room, under it. The part next to the file tells two files of one name apart,
/// so a long one is cut at its beginning. All of it is in the tooltip, and
/// under **Read** for whoever has no mouse.
fn folder_line(index: usize, folder: SharedString, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let whole = folder.clone();
    div()
        .id(("knowledge-auto-folder", index))
        .test_support()
        .flex_1()
        .min_w(t.layout.filter_width)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_start()
        .child(folder)
        .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
}

/// The words in the file that a finding was read from, and where they stand.
fn wording(
    shell: &Shell,
    index: usize,
    reference: &sovra_core::file_index::PassageRef,
    location: &str,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let source = &shell.file_index.state.browser;
    if let Some(passage) = &source.preview {
        let words =
            SharedString::from(sovra_core::file_index::passage_wording(&passage.text).to_owned());
        return v_flex()
            .w_full()
            .min_w_0()
            .gap(design::tokens(cx).space.compact)
            .child(
                div()
                    .id(("knowledge-auto-wording", index))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(words.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Reading, cx)
                    .child(words),
            )
            .child(parts::caption(
                "knowledge-auto-wording-place",
                location.to_owned(),
                cx,
            ))
            .into_any_element();
    }
    let Some(error) = &source.preview_error else {
        return told("knowledge-auto-wording-loading", "Reading the wording…", cx);
    };
    let reference = reference.clone();
    parts::problem(
        "knowledge-auto-wording-error",
        error.clone(),
        Some(
            design::calm_button("knowledge-auto-wording-retry", "Try again", cx)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let command = shell.file_index.state.browser.preview(reference.clone());
                    shell.index_command(command, cx);
                }))
                .into_any_element(),
        ),
        cx,
    )
}
