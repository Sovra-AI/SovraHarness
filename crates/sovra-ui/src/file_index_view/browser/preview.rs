//! One file: what it is, what was read from it part by part, and what it said
//! before. The file itself is never opened or changed here.

use super::*;
use sovra_core::file_index::{FileVersion, HistoryPassageRef, passage_wording};

pub(super) fn render(shell: &Shell, entry: &CatalogEntry, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let back = design::text_button("close-index-preview", "Back to the files", cx)
        .icon(IconName::ChevronLeft)
        .on_click(cx.listener(|shell, _, _, cx| shell.close_index_file(cx)));
    v_flex()
        .id("index-file-details")
        .test_support()
        .role(Role::Group)
        .aria_label(entry.path.clone())
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(parts::panel_head(
            back,
            "index-file-title",
            words::file_name(&entry.path).to_owned(),
            Vec::new(),
            cx,
        ))
        .child(about(shell, entry, cx))
        .child(wording(shell, entry, cx))
        .children(
            entry
                .first_passage
                .is_some()
                .then(|| versions(shell, entry, cx)),
        )
        .into_any_element()
}

/// What the file is, where it is, and when it was read and changed.
fn about(shell: &Shell, entry: &CatalogEntry, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let zone = shell.state.local_zone_or_utc();
    let size = entry
        .byte_size
        .is_none()
        .then_some("Its size is not known.");
    let mut dates = Vec::new();
    if let Some(read) = entry.observed_at {
        let did = if entry.extraction == ExtractionState::Failed {
            "Tried to read it"
        } else {
            "Read"
        };
        dates.push(format!("{did} on {}.", words::day(&zone, read)));
    }
    if let Some(changed) = entry.modified_at {
        dates.push(format!("Last changed on {}.", words::day(&zone, changed)));
    }
    dates.extend(size.map(str::to_owned));
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(bits::note(
            "index-file-kind",
            words::file_line(entry),
            Role::Note,
            cx,
        ))
        .child(bits::note(
            "index-file-place",
            format!("In {}: {}", entry.root_path, entry.path),
            Role::Note,
            cx,
        ))
        .children(
            (!dates.is_empty())
                .then(|| bits::note("index-file-dates", dates.join(" "), Role::Note, cx)),
        )
        .children(entry.note.clone().map(|note| {
            div().pt(t.space.compact).child(bits::note(
                "index-file-note",
                words::noted(&note),
                Role::Note,
                cx,
            ))
        }))
        .into_any_element()
}

/// What was read from the file, one part at a time.
fn wording(shell: &Shell, entry: &CatalogEntry, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let state = &shell.file_index.state.browser;
    let panel = v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(parts::section_title(
            "index-preview-title",
            "What Sovra read",
            cx,
        ));
    let Some(first) = &entry.first_passage else {
        return panel
            .child(bits::note(
                "index-preview-none",
                "There are no words from this file to show. You can still find it by its name. If you change the file, read the folder again in its settings.",
                Role::Note,
                cx,
            ))
            .into_any_element();
    };
    // Another page of Knowledge can have asked for a part of some other file.
    let reference = state
        .preview_reference
        .as_ref()
        .filter(|shown| shown.root_id == entry.root_id && shown.file_id == entry.file_id);
    let ordinal = reference.unwrap_or(first).ordinal;
    let several = entry.passage_count > 1;
    let mut panel = panel.children(several.then(|| {
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(bits::progress(
                "index-preview-position",
                format!("Part {} of {}", u64::from(ordinal) + 1, entry.passage_count),
                cx,
            ))
            .child(part_presses(entry, ordinal, state.previewing, cx))
    }));
    if state.previewing && reference.is_some() {
        panel = panel.child(bits::progress(
            "index-preview-loading",
            "Getting the words…",
            cx,
        ));
    } else if state.preview_error.is_some() || reference.is_none() {
        let words = state
            .preview_error
            .clone()
            .filter(|_| reference.is_some())
            .unwrap_or_else(|| "These words are not open any more.".into());
        panel = panel.child(parts::problem(
            "index-preview-problem",
            words,
            Some(
                design::in_sight(
                    design::calm_button("index-preview-retry", "Try again", cx).on_click(
                        cx.listener(move |shell, _, _, cx| {
                            shell.file_index.state.browser.close_preview();
                            shell.preview_index_part(ordinal, cx);
                        }),
                    ),
                )
                .into_any_element(),
            ),
            cx,
        ));
    }
    if let Some(passage) = state.preview.as_ref().filter(|_| reference.is_some()) {
        panel = panel
            .child(text(
                "index-preview-text",
                passage_wording(&passage.text),
                &shell.file_index.browser.preview_scroll,
                cx,
            ))
            .child(
                bits::presses(cx)
                    .child(answers::save(
                        shell,
                        "save-shown-answer".into(),
                        &passage.reference,
                        cx,
                    ))
                    .child(div().min_w_0().child(bits::note(
                        "index-preview-lines",
                        format!(
                            "From {} of what was read.",
                            words::lines(passage.start_line, passage.end_line)
                        ),
                        Role::Note,
                        cx,
                    ))),
            );
    }
    if several {
        panel = panel.child(bits::note(
            "index-preview-about",
            "Sovra keeps a long file in parts. They are not the pages of the file.",
            Role::Note,
            cx,
        ));
    }
    panel.into_any_element()
}

/// Wording that can be long, in a box of its own that scrolls.
fn text(
    id: &'static str,
    words: &str,
    scroll: &gpui_kit::ScrollHandle,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let words = words.to_owned();
    design::scrolls_before_its_page(
        scroll,
        div()
            .id(id)
            .test_support()
            .role(Role::Note)
            .aria_label(words.clone())
            .w_full()
            .min_w_0()
            .max_h(t.layout.index_preview_height)
            .overflow_y_scroll()
            .track_scroll(scroll)
            .p(t.space.small)
            .rounded(t.radius.card)
            .bg(t.subtle)
            .whitespace_normal()
            .sovra_text(TextRole::Body, cx)
            .child(design::paragraph(words)),
    )
}

fn part_presses(
    entry: &CatalogEntry,
    ordinal: u32,
    waiting: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let last = entry
        .passage_count
        .checked_sub(1)
        .and_then(|n| u32::try_from(n).ok());
    let places = [
        ("index-preview-first", "First", (ordinal > 0).then_some(0)),
        ("index-preview-previous", "Previous", ordinal.checked_sub(1)),
        (
            "index-preview-next",
            "Next",
            ordinal
                .checked_add(1)
                .filter(|n| u64::from(*n) < entry.passage_count),
        ),
        ("index-preview-last", "Last", last.filter(|n| *n != ordinal)),
    ];
    bits::presses(cx).children(places.map(|(id, label, target)| {
        design::in_sight(
            design::resting(
                design::calm_button(id, label, cx).accessibility_label(format!("{label} part")),
                waiting || target.is_none(),
                cx,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                if let Some(target) = target {
                    shell.preview_index_part(target, cx);
                }
            })),
        )
    }))
}

/// What the file said the other times it was read. Asked for when it is opened.
fn versions(shell: &Shell, entry: &CatalogEntry, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let state = &shell.file_index.state.versions;
    let open = state.shows(&entry.root_id, &entry.file_id);
    let (root_id, file_id) = (entry.root_id.clone(), entry.file_id.clone());
    let fold = h_flex().child(design::in_sight(
        bits::fold("index-versions", "Earlier versions", open, cx).on_click(cx.listener(
            move |shell, _, _, cx| {
                let versions = &mut shell.file_index.state.versions;
                if open {
                    versions.close();
                    cx.notify();
                } else {
                    let command = versions.open(&root_id, &file_id);
                    shell.index_command(command, cx);
                }
            },
        )),
    ));
    let part = v_flex().w_full().min_w_0().gap(t.space.small).child(fold);
    if !open {
        return part.into_any_element();
    }
    let mut part = part;
    // The newest reading is what stands above this already.
    let earlier: Vec<_> = state.versions.iter().enumerate().skip(1).collect();
    if state.loaded && earlier.is_empty() && state.next_before.is_none() {
        part = part.child(bits::progress(
            "index-versions-none",
            "The file has said the same every time Sovra read it.",
            cx,
        ));
    }
    for (index, version) in earlier {
        part = part.child(version_line(shell, index, version, cx));
    }
    if state.loading {
        part = part.child(bits::progress(
            "index-versions-loading",
            "Looking for earlier versions…",
            cx,
        ));
    }
    if let Some(error) = &state.error {
        part = part.child(parts::problem(
            "index-versions-problem",
            format!("The earlier versions cannot be shown now. {error}"),
            Some(older("index-versions-retry", "Try again", cx)),
            cx,
        ));
    } else if state.next_before.is_some() && !state.loading {
        part = part.child(h_flex().child(older("index-versions-older", "Show older versions", cx)));
    }
    part.into_any_element()
}

fn older(id: &'static str, words: &'static str, cx: &mut Context<Shell>) -> AnyElement {
    design::in_sight(
        design::text_button(id, words, cx).on_click(cx.listener(|shell, _, _, cx| {
            if let Some(command) = shell.file_index.state.versions.more() {
                shell.index_command(command, cx);
            }
        })),
    )
    .into_any_element()
}

/// One earlier reading. Pressing it shows its wording right under it.
fn version_line(
    shell: &Shell,
    index: usize,
    version: &FileVersion,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let day = words::day(&shell.state.local_zone_or_utc(), version.read_on);
    let size = version
        .byte_size
        .map(sovra_core::file_index::live::size_words);
    let Some(first) = version.first.clone().filter(|_| version.present) else {
        let words = if version.present {
            format!("Read on {day}. There were no words in it.")
        } else {
            format!("On {day} the file was not in the folder.")
        };
        return bits::note(("index-version-gap", index), words, Role::Note, cx);
    };
    let state = &shell.file_index.state.versions;
    let reading = state
        .reading
        .as_ref()
        .filter(|shown| shown.observation == first.observation);
    let here = reading.is_some();
    let name = size.map_or_else(
        || format!("Read on {day}"),
        |size| format!("Read on {day} · {size}"),
    );
    let asked = first.clone();
    let press = bits::fold(("index-version", index), name, here, cx).on_click(cx.listener(
        move |shell, _, _, cx| {
            if here {
                shell.file_index.state.versions.close_text();
                cx.notify();
            } else {
                shell.read_index_version(asked.clone(), cx);
            }
        },
    ));
    let mut line = v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(h_flex().child(design::in_sight(press)));
    let Some(reading) = reading else {
        return line.into_any_element();
    };
    if let Some(error) = &state.text_error {
        let again = reading.clone();
        line = line.child(parts::problem(
            "index-version-problem",
            format!("This version cannot be shown now. {error}"),
            Some(
                design::in_sight(
                    design::calm_button("index-version-retry", "Try again", cx).on_click(
                        cx.listener(move |shell, _, _, cx| {
                            shell.read_index_version(again.clone(), cx);
                        }),
                    ),
                )
                .into_any_element(),
            ),
            cx,
        ));
    } else if let Some(passage) = &state.text {
        line = line.child(text(
            "index-version-text",
            passage_wording(&passage.text),
            &shell.file_index.browser.version_scroll,
            cx,
        ));
    } else {
        line = line.child(bits::progress(
            "index-version-loading",
            "Getting the words…",
            cx,
        ));
    }
    if version.parts > 1 {
        line = line.child(version_parts(reading, version.parts, cx));
    }
    line.into_any_element()
}

fn version_parts(
    reading: &HistoryPassageRef,
    parts: u64,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let ordinal = reading.ordinal;
    let at = |ordinal: u32| HistoryPassageRef {
        ordinal,
        ..reading.clone()
    };
    let places = [
        (
            "index-version-previous",
            "Previous",
            ordinal.checked_sub(1).map(at),
        ),
        (
            "index-version-next",
            "Next",
            ordinal
                .checked_add(1)
                .filter(|n| u64::from(*n) < parts)
                .map(at),
        ),
    ];
    bits::presses(cx)
        .children(places.map(|(id, label, target)| {
            design::in_sight(
                design::resting(
                    design::calm_button(id, label, cx)
                        .accessibility_label(format!("{label} part of this version")),
                    target.is_none(),
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(target) = target.clone() {
                        shell.read_index_version(target, cx);
                    }
                })),
            )
        }))
        .child(div().min_w_0().child(bits::progress(
            "index-version-position",
            format!("Part {} of {parts}", u64::from(ordinal) + 1),
            cx,
        )))
}

impl Shell {
    fn read_index_version(&mut self, reference: HistoryPassageRef, cx: &mut Context<Self>) {
        self.file_index
            .browser
            .version_scroll
            .set_offset(gpui_kit::Point::default());
        let command = self.file_index.state.versions.read(reference);
        self.index_command(command, cx);
    }
}
