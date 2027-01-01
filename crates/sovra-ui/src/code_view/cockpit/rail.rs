//! The rail beside the card: the files the session in front edited, with the one
//! the waiting request is about marked and first, what Sovra knows of its
//! checks, and whether its changes are saved.
//!
//! Everything here is read, nothing is pressed: each line is a fact Sovra
//! already has (`sovra_core::code::cockpit::files`).

use super::*;
use crate::code_view::agents::caption;
use sovra_core::code::cockpit::{EditedFile, files, more_words};

/// The files a rail beside the card lists before it says how many more there are.
pub(super) const DOCKED_FILES: usize = 50;
/// The same for a rail opened under the card, where the conversation and the
/// rest of the page follow it.
pub(super) const INLINE_FILES: usize = 6;

/// "Files edited 6 · Changes not saved yet": the rail as one line.
fn line_words(front: &Front) -> String {
    match front.files.len() + front.more_files {
        0 => format!("No files edited · {}", front.changes),
        count => format!("Files edited {count} · {}", front.changes),
    }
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
        let mut listed = v_flex()
            .id("code-cockpit-files")
            .test_support()
            .role(Role::List)
            .aria_label(files_says(front))
            .w_full()
            .min_w_0()
            .gap(t.space.hair);
        if front.files.is_empty() {
            listed = listed.child(
                caption(files::NO_FILES, cx)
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
                caption(more.clone(), cx)
                    .id("code-cockpit-files-more")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(format!("{more} files")),
            );
        }
        let changes = v_flex()
            .id("code-cockpit-changes")
            .test_support()
            .role(Role::Note)
            .aria_label(match front.copy_line {
                Some(copy) => format!("Changes: {}. {copy}", front.changes),
                None => format!("Changes: {}", front.changes),
            })
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .child(caption(front.changes.clone(), cx))
            .children(front.copy_line.map(|copy| caption(copy, cx)));
        let checks = caption(files::NO_CHECKS, cx)
            .id("code-cockpit-checks")
            .test_support()
            .role(Role::Note)
            .aria_label(format!("Checks: {}", files::NO_CHECKS));
        let inside = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.small)
            .child(Self::rail_part(
                "Files edited",
                (count > 0).then(|| count.to_string()),
                listed.into_any_element(),
                cx,
            ))
            .child(Self::rail_part(
                "Checks",
                None,
                checks.into_any_element(),
                cx,
            ))
            .child(Self::rail_part(
                "Changes",
                None,
                changes.into_any_element(),
                cx,
            ));
        let rail = div()
            .id("code-cockpit-rail")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("What {} changed", front.name))
            .min_w_0()
            .sovra_surface(Surface::Subtle, cx);
        if docked {
            let width = if self.cockpit.width >= design::WidthClass::Large {
                t.cockpit.rail_width
            } else {
                t.cockpit.rail_width_narrow
            };
            // Its lines stand in a layer over the rail's room: a long list of
            // files scrolls there and never makes the page taller.
            rail.relative()
                .flex_shrink_0()
                .w(width)
                .border_l_1()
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
            rail.w_full()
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
            .gap(t.space.compact)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(heading),
                    )
                    .children(beside.map(|beside| div().flex_shrink_0().child(beside))),
            )
            .child(lines)
    }

    /// One file: its folders dimmed before its name, the lines added and
    /// removed where Sovra counted them, and under that why it is marked. The
    /// file the waiting request is about has a bar at its side, and says why in
    /// words, so it is not known by colour alone.
    fn cockpit_file(index: usize, file: &EditedFile, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let (folders, name) = file.parts();
        let path = h_flex()
            .flex_1()
            .min_w_0()
            .sovra_text(TextRole::Caption, cx)
            .children((!folders.is_empty()).then(|| {
                div()
                    .min_w_0()
                    // The folders give way first: the name is what is read.
                    .flex_shrink(4.)
                    .truncate()
                    .text_color(t.text_secondary)
                    .child(folders.to_owned())
            }))
            .child(div().min_w_0().truncate().child(name.to_owned()));
        let first = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .child(path)
            .children(file.counts().map(|counts| {
                div()
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(counts)
            }));
        let bar = if file.pending {
            cx.theme().warning
        } else {
            design::unseen()
        };
        v_flex()
            .id(SharedString::from(format!("code-cockpit-file-{index}")))
            .test_support()
            .role(Role::ListItem)
            .aria_label(file.says())
            .w_full()
            .min_w_0()
            .pl(t.space.small)
            .border_l_2()
            .border_color(bar)
            .child(first)
            .children(file.why.map(|why| caption(why, cx)))
            .into_any_element()
    }
}
