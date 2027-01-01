//! The Cockpit's title row: the project and its branch, how many sessions wait
//! and why, and the two ways on (**All sessions**, **New session**).

use super::*;

/// The part of a count's id that names its need.
fn need_id(need: Need) -> &'static str {
    match need {
        Need::Request => "request",
        Need::Stuck => "stuck",
        Need::CheckFailing => "failing",
        Need::Ready => "ready",
    }
}

/// What a count says to a screen reader: how many, why, and what pressing does.
fn count_says(need: Need, count: usize) -> String {
    let what = match (need, count) {
        (Need::Request, 1) => "1 session needs you".to_owned(),
        (Need::Request, count) => format!("{count} sessions need you"),
        (Need::Stuck, 1) => "1 session is stuck".to_owned(),
        (Need::Stuck, count) => format!("{count} sessions are stuck"),
        (Need::CheckFailing, 1) => "1 check is failing".to_owned(),
        (Need::CheckFailing, count) => format!("{count} checks are failing"),
        (Need::Ready, 1) => "1 session is ready to review".to_owned(),
        (Need::Ready, count) => format!("{count} sessions are ready to review"),
    };
    format!("{what}. Show the first")
}

impl CodeView {
    /// The title row.
    pub(super) fn cockpit_title(&self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let compact = self.cockpit.width == design::WidthClass::Compact;
        let name = h_flex()
            .min_w_0()
            .flex_shrink(1.)
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .id("code-cockpit-project")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(format!("Cockpit: {}", shown.project))
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Item, cx)
                    .child(shown.project.clone()),
            )
            .children(shown.branch.clone().map(|branch| {
                h_flex()
                    .id("code-cockpit-branch")
                    .test_support()
                    .aria_label(format!("Branch {branch}"))
                    // A long branch is cut, and never takes more than half of
                    // the name's room: the project stays readable beside it.
                    .min_w_0()
                    .max_w(gpui_kit::relative(0.5))
                    .items_center()
                    .gap(t.space.hair)
                    .text_color(t.text_secondary)
                    .child(Icon::new(IconName::GitBranch).small().flex_shrink_0())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Caption, cx)
                            .child(branch),
                    )
            }));
        let mut row = h_flex()
            .id("code-cockpit-title")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_x(t.space.small)
            .gap_y(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact)
            .sovra_surface(Surface::Chrome, cx)
            .child(name);
        row = if compact {
            row.child(Self::cockpit_counts_folded(shown, cx))
        } else {
            row.children(Self::cockpit_counts(shown, cx))
        };
        if shown.elsewhere > 0 {
            let words = match shown.elsewhere {
                1 => "1 needs you in another project".to_owned(),
                count => format!("{count} need you in other projects"),
            };
            let way = "Open Sessions, where every project is listed";
            // A narrow page keeps the number beside the folder: that something
            // waits elsewhere, and how much, is seen at every width.
            let (label, tip) = if compact {
                (shown.elsewhere.to_string(), format!("{words}. {way}"))
            } else {
                (words.clone(), way.to_owned())
            };
            row = row.child(
                design::button("code-cockpit-elsewhere", label, cx)
                    .ghost()
                    .small()
                    .icon(IconName::Folder)
                    .accessibility_label(format!("{words}. Show every project's sessions"))
                    .tooltip(tip)
                    .on_click(cx.listener(|view, _, _, cx| view.show_agents(cx))),
            );
        }
        row.child(div().flex_1())
            .child(
                design::button(
                    "code-cockpit-all",
                    if compact { "" } else { "All sessions" },
                    cx,
                )
                .ghost()
                .small()
                .icon(IconName::LayoutGrid)
                .accessibility_label("All sessions")
                .tooltip("What every session of this project is working on")
                .selected(self.cockpit.state.front.is_none())
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cockpit_show(None, window, cx);
                })),
            )
            .child(
                design::button(
                    "code-cockpit-new",
                    if compact { "" } else { "New session" },
                    cx,
                )
                .primary()
                .small()
                .icon(IconName::Plus)
                .accessibility_label("New session")
                .tooltip("Start a new coding session")
                .on_click(cx.listener(|view, _, window, cx| view.show_new_agent(window, cx))),
            )
            .into_any_element()
    }

    /// One chip per reason sessions wait, or "All clear".
    fn cockpit_counts(shown: &Shown, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let chips: Vec<AnyElement> = rules::counts(&shown.queue)
            .into_iter()
            .filter(|(_, count)| *count > 0)
            .map(|(need, count)| {
                let first = shown
                    .queue
                    .iter()
                    .find(|waiting| waiting.need == need)
                    .map(|waiting| waiting.item.clone());
                design::button(
                    format!("code-cockpit-count-{}", need_id(need)),
                    format!("{} {count}", need.count_label()),
                    cx,
                )
                .ghost()
                .small()
                .child(mark(Some(need), AgentState::Quiet, cx))
                .accessibility_label(count_says(need, count))
                .tooltip(count_says(need, count))
                .on_click(cx.listener(move |view, _, window, cx| {
                    let Some(Item::Session(id)) = first.clone() else {
                        return;
                    };
                    view.cockpit_show(Some(id), window, cx);
                }))
                .into_any_element()
            })
            .collect();
        if chips.is_empty() {
            vec![Self::cockpit_all_clear(cx)]
        } else {
            chips
        }
    }

    /// In a narrow page: one chip for everything that waits.
    fn cockpit_counts_folded(shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let (label, says) = match shown.queue.len() {
            0 => return Self::cockpit_all_clear(cx),
            1 => (
                "1 needs you".to_owned(),
                "1 session needs you. Show it".to_owned(),
            ),
            count => (
                format!("{count} need you"),
                format!("{count} sessions need you. Show the first"),
            ),
        };
        let need = shown.queue.first().map(|first| first.need);
        design::button("code-cockpit-counts", label, cx)
            .ghost()
            .small()
            .child(mark(need, AgentState::Quiet, cx))
            .accessibility_label(says)
            .on_click(cx.listener(|view, _, window, cx| {
                view.cockpit_feed(Input::Head, window, cx);
            }))
            .into_any_element()
    }

    fn cockpit_all_clear(cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .id("code-cockpit-all-clear")
            .test_support()
            .role(Role::Status)
            .aria_label("All clear: no session needs you")
            .flex_shrink_0()
            .items_center()
            .gap(t.space.hair)
            .child(mark(Some(Need::Ready), AgentState::Quiet, cx))
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("All clear"),
            )
            .into_any_element()
    }

    /// Sessions other programs run outside Sovra have no seat. While one of them
    /// waits for input the page says so, with the way to it.
    pub(super) fn cockpit_outside(waiting: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let words = match waiting {
            0 => return None,
            1 => "1 session run outside Sovra needs you".to_owned(),
            count => format!("{count} sessions run outside Sovra need you"),
        };
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .px(t.space.small)
                .py(t.space.compact)
                .sovra_surface(Surface::Chrome, cx)
                .child(mark(Some(Need::Request), AgentState::Quiet, cx))
                .child(
                    div()
                        .id("code-cockpit-outside")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(words.clone())
                        .min_w_0()
                        .flex_1()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .child(words),
                )
                .child(
                    design::button("code-cockpit-outside-manage", "Manage sessions", cx)
                        .ghost()
                        .small()
                        .tooltip("Open Sessions, where they are listed")
                        .on_click(cx.listener(|view, _, _, cx| view.show_agents(cx))),
                )
                .into_any_element(),
        )
    }
}
