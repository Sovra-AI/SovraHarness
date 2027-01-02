//! The rail beside the card: the files the session in front edited, with the one
//! the waiting request is about filled and first, and whether its changes are
//! saved. Beside the card it is a flush column with a hairline at its start, as
//! the chosen drawing has it.
//!
//! Everything here is read, nothing is pressed: each line is a fact Sovra
//! already has (`sovra_core::code::cockpit::files`). A part with nothing true
//! to say is left out: there is no **Checks** part until Sovra reads what a
//! test run reported, no **Changes** part for a session that changed nothing,
//! and no **Files edited** part for a session that edited no file itself in a
//! folder that has changes: "Nothing changed yet" over "Not saved yet: 1 file
//! changed" would contradict itself.

use super::*;
use gpui_kit::FontWeight;
use sovra_core::code::cockpit::{
    EditedFile, FilesPart, changes_note, files, files_count, files_part, more_words, rail_line,
};

/// The files a rail beside the card lists before it says how many more there are.
pub(super) const DOCKED_FILES: usize = 50;
/// The same for a rail opened under the card, where the conversation and the
/// rest of the page follow it.
pub(super) const INLINE_FILES: usize = 6;

/// "Files edited 6 · Not saved yet: 6 files changed": the rail as one line.
fn line_words(front: &Front) -> String {
    rail_line(
        front.files.len() + front.more_files,
        front.save,
        &front.changes,
    )
}

/// "Files edited: 6", or "Files edited: none".
fn files_says(front: &Front) -> String {
    match front.files.len() + front.more_files {
        0 => "Files edited: none".to_owned(),
        count => format!("Files edited: {count}"),
    }
}

impl CodeView {
    /// The rail of the session in front. `docked` beside the card it has a
    /// width of its own and scrolls in its room; otherwise it is one line under
    /// the card that opens in place, so a narrow page keeps the answers and the
    /// conversation in sight.
    pub(super) fn cockpit_rail(
        &self,
        front: &Front,
        docked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let count = front.files.len() + front.more_files;
        let quiet = |words: String, cx: &App| {
            div()
                .w_full()
                .min_w_0()
                .py(t.space.compact)
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(cx.theme().muted_foreground)
                .child(words)
        };
        // No width of its own: a file's row reaches past the words on both
        // sides, so its fill stands out while its words line up with the heading.
        let mut listed = v_flex()
            .id("code-cockpit-files")
            .test_support()
            .role(Role::List)
            .aria_label(files_says(front))
            .min_w_0();
        // What the session edited through its own steps and what its folder
        // holds are two sources (`files_part`): with no file of its own and
        // changes in the folder, this part is left out and Changes speaks.
        let part = files_part(count, front.save);
        if part == FilesPart::Nothing {
            listed = listed.child(
                quiet(files::NO_FILES.to_owned(), cx)
                    .id("code-cockpit-no-files")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(files::NO_FILES),
            );
        }
        for (index, file) in front.files.iter().enumerate() {
            listed = listed.child(Self::cockpit_file(index, file, cx));
        }
        if let Some(more) = more_words(front.more_files) {
            listed = listed.child(
                quiet(more.clone(), cx)
                    .id("code-cockpit-files-more")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(format!("{more} files")),
            );
        }
        let note = changes_note(&front.changes, front.save, &front.focus.place.name, count);
        // Where its work is belongs with what is said of its changes. Alone it is
        // said only when something waits there.
        let copy = front
            .copy_line
            .filter(|copy| note.is_some() || *copy != files::COPY_IN);
        let said: Vec<String> = note.into_iter().chain(copy.map(str::to_owned)).collect();
        let changes = (!said.is_empty()).then(|| {
            let line = |words: String, cx: &App| {
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Small, cx)
                    .text_color(t.text_secondary)
                    .child(words)
            };
            let lines = v_flex()
                .id("code-cockpit-changes")
                .test_support()
                .role(Role::Note)
                .aria_label(format!("Changes: {}", said.join(" ")))
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .pb(t.cockpit.gap)
                .children(said.iter().map(|words| line(words.clone(), cx)));
            Self::rail_part("Changes", None, lines.into_any_element(), cx)
        });
        let inside = v_flex()
            .w_full()
            .min_w_0()
            .children(match part {
                FilesPart::List | FilesPart::Nothing => Some(Self::rail_part(
                    "Files edited",
                    Some(files_count(count)),
                    listed.into_any_element(),
                    cx,
                )),
                FilesPart::Hidden => None,
            })
            .children(changes);
        let rail = div()
            .id("code-cockpit-rail")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("What {} changed", front.name))
            .min_w_0();
        if docked {
            let width = if self.cockpit.width >= design::WidthClass::Large {
                t.cockpit.rail_width
            } else {
                t.cockpit.rail_width_narrow
            };
            // A flush, square column with one hairline where it meets the page.
            // Its lines stand in a layer over the rail's room: a long list of
            // files scrolls there and never makes the page taller.
            rail.relative()
                .flex_shrink_0()
                .w(width)
                .bg(t.subtle)
                .map(|rail| {
                    if design::is_rtl(cx) {
                        rail.border_r_1()
                    } else {
                        rail.border_l_1()
                    }
                })
                .border_color(cx.theme().border)
                .child(
                    div()
                        .id("code-cockpit-rail-room")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .overflow_y_scroll()
                        .child(inside),
                )
                .into_any_element()
        } else {
            let open = self.cockpit.rail == Fold::Open;
            let words = line_words(front);
            // "Checking…" ends itself: no full stop after it.
            let stop = if words.ends_with(['.', '…']) {
                ""
            } else {
                "."
            };
            let toggle = design::button("code-cockpit-rail-toggle", "", cx)
                .ghost()
                .small()
                .w_full()
                .accessibility_label(format!(
                    "{words}{stop} {}",
                    if open {
                        "Hide the files"
                    } else {
                        "Show the files"
                    }
                ))
                .selected(open)
                .toggled(open)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Caption, cx)
                                .child(words),
                        )
                        .child(
                            Icon::new(if open {
                                IconName::ChevronUp
                            } else {
                                IconName::ChevronDown
                            })
                            .small()
                            .flex_shrink_0(),
                        ),
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.cockpit.rail = match view.cockpit.rail {
                        Fold::Line => Fold::Open,
                        Fold::Open => Fold::Line,
                    };
                    cx.notify();
                }));
            rail.sovra_surface(Surface::Subtle, cx)
                .w_full()
                .flex_shrink_0()
                .rounded(t.radius.small)
                .child(toggle)
                .children(open.then_some(inside))
                .into_any_element()
        }
    }

    /// One part of the rail: what it is, a count beside that, and its lines.
    fn rail_part(
        heading: &'static str,
        beside: Option<String>,
        lines: AnyElement,
        cx: &App,
    ) -> gpui_kit::Div {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .pt(t.space.medium)
            .px(t.cockpit.rail_pad)
            .pb(t.space.snug)
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_baseline()
                    .gap(t.space.small)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(heading),
                    )
                    .children(beside.map(|beside| {
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(beside)
                    })),
            )
            .child(lines)
    }

    /// One file: its folders dimmed before its name, the lines added and
    /// removed where Sovra counted them, and under that why it stands out. The
    /// file the waiting request is about is filled in the colour of a session
    /// that needs the person, and says why in words, so it is not known by
    /// colour alone.
    fn cockpit_file(index: usize, file: &EditedFile, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let tone = design::Standing::Needs.tone(cx);
        let muted = cx.theme().muted_foreground;
        let (folders, name) = file.parts();
        let path = h_flex()
            .flex_1()
            .min_w_0()
            .sovra_text(TextRole::Note, cx)
            .children((!folders.is_empty()).then(|| {
                div()
                    .min_w_0()
                    // The folders give way first: the name is what is read.
                    .flex_shrink(4.)
                    .truncate()
                    .text_color(muted)
                    .child(folders.to_owned())
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.to_owned()),
            );
        // The sign stands before each number, so green and red are not the only
        // way to tell added from removed.
        let counts = file.added.zip(file.removed).map(|(added, removed)| {
            h_flex()
                .flex_shrink_0()
                .gap(t.space.compact)
                .sovra_text(TextRole::Small, cx)
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .child(
                    div()
                        .text_color(t.diff.added_text)
                        .child(format!("+{added}")),
                )
                .child(
                    div()
                        .text_color(t.diff.removed_text)
                        .child(format!("\u{2212}{removed}")),
                )
        });
        let first = h_flex()
            .w_full()
            .min_w_0()
            .items_baseline()
            .gap(t.cockpit.gap)
            .child(path)
            .children(counts);
        let why = file.why.map(|why| {
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(if file.pending { tone.ink } else { muted })
                .child(why)
        });
        v_flex()
            .id(SharedString::from(format!("code-cockpit-file-{index}")))
            .test_support()
            .role(Role::ListItem)
            .aria_label(file.says())
            .min_w_0()
            // The row reaches as far past its words as it is padded.
            .mx(-t.cockpit.gap)
            .px(t.cockpit.gap)
            .py(t.cockpit.inset_row)
            .rounded(t.cockpit.line_radius)
            .when(file.pending, |row| row.bg(tone.ground))
            .child(first)
            .children(why)
            .into_any_element()
    }
}
