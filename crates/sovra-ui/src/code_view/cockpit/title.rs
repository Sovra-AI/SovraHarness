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

/// How a count of this need stands: its colours and its shape. A failing check
/// is drawn as a stuck session is.
fn standing(need: Need) -> design::Standing {
    design::Standing::of(Some(need), AgentState::Quiet)
}

impl CodeView {
    /// The title row: the drawing's 40 high bar on the ground of the seats under
    /// it, with the name in bold, the counts as filled pills and the two ways on.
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
                    .sovra_text(TextRole::Note, cx)
                    .font_weight(gpui_kit::FontWeight::BOLD)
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
                    .gap(t.space.compact)
                    .text_color(cx.theme().muted_foreground)
                    .child(Icon::new(IconName::GitBranch).xsmall().flex_shrink_0())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Caption, cx)
                            .child(branch),
                    )
            }));
        // The counts stand a little further from the name than from each other.
        let counts = h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.snug)
            .when(!compact, |counts| counts.pl(t.cockpit.gap));
        let counts = if compact {
            counts.child(Self::cockpit_counts_folded(shown, cx))
        } else {
            counts.children(Self::cockpit_counts(shown, cx))
        };
        let mut row = h_flex()
            .id("code-cockpit-title")
            .test_support()
            .w_full()
            .min_w_0()
            .min_h(t.cockpit.title_height)
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_x(if compact {
                t.space.small
            } else {
                t.cockpit.band_pad
            })
            .gap_y(t.space.compact)
            .pl(t.cockpit.band_pad)
            .pr(t.cockpit.inset)
            // Six over and under the 28 of its buttons is the row's 40. A row
            // that breaks at a large text size keeps the same air.
            .py(t.space.snug)
            .sovra_surface(Surface::Chrome, cx)
            .child(name)
            .child(counts);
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
                // A plain chip of the row, as the drawing's chip of a pull
                // request is: the button ground, a small radius, small words.
                Self::title_button("code-cockpit-elsewhere", cx)
                    .rounded(t.radius.small)
                    .px(t.cockpit.gap)
                    .child(Self::title_words(IconName::Folder, label, None, cx))
                    .accessibility_label(format!("{words}. Show every project's sessions"))
                    .tooltip(tip)
                    .on_click(cx.listener(|view, _, _, cx| view.show_agents(cx))),
            );
        }
        // **All sessions** looks the same on every screen, as in the drawing: a
        // second, chosen fill would compete with New session. That the calm
        // screen is the one showing is still said to a screen reader.
        let all = Self::title_button("code-cockpit-all", cx)
            .accessibility_label("All sessions")
            .tooltip("What every session of this project is working on")
            .toggled(self.cockpit.state.front.is_none())
            .on_click(cx.listener(|view, _, window, cx| {
                view.cockpit_show(None, window, cx);
            }));
        let new = Self::title_button("code-cockpit-new", cx)
            .primary()
            .accessibility_label("New session")
            .tooltip("Start a new coding session")
            .on_click(cx.listener(|view, _, window, cx| view.show_new_agent(window, cx)));
        // A narrow page keeps the two signs; the words and their keys need room.
        let (all, new) = if compact {
            (
                all.icon(IconName::LayoutGrid)
                    .w(t.layout.compact_control_height),
                new.icon(IconName::Plus).w(t.layout.compact_control_height),
            )
        } else {
            (
                all.px(t.cockpit.inset).child(Self::title_words(
                    IconName::LayoutGrid,
                    "All sessions",
                    Some(("E", design::KeyOn::Button)),
                    cx,
                )),
                new.px(t.cockpit.inset).child(Self::title_words(
                    IconName::Plus,
                    "New session",
                    Some(("N", design::KeyOn::Primary)),
                    cx,
                )),
            )
        };
        row.child(div().flex_1())
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(all)
                    .child(new),
            )
            .into_any_element()
    }

    /// A button of the title row: the drawing's small one, 28 high. It is on the
    /// plain button ground until it is made the filled one.
    fn title_button(id: &'static str, cx: &App) -> gpui_kit::component::button::Button {
        let t = design::tokens(cx);
        design::button(id, "", cx)
            .flex_shrink_0()
            .h(t.layout.compact_control_height)
            .min_h(t.layout.compact_control_height)
    }

    /// What such a button holds: its sign, its words in the drawing's 12.5 and,
    /// where there is one, the key that does the same.
    fn title_words(
        icon: IconName,
        words: impl Into<SharedString>,
        key: Option<(&'static str, design::KeyOn)>,
        cx: &App,
    ) -> gpui_kit::Div {
        let t = design::tokens(cx);
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.small)
            .child(Icon::new(icon).small().flex_shrink_0())
            .child(
                div()
                    .whitespace_nowrap()
                    .sovra_text(TextRole::Small, cx)
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .child(words.into()),
            )
            .children(key.map(|(key, on)| design::key_cap(key, on, cx)))
    }

    /// One filled pill per reason sessions wait, or "All clear".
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
                design::tone_pill_button(
                    format!("code-cockpit-count-{}", need_id(need)),
                    standing(need),
                    need.count_label(),
                    Some(count),
                    cx,
                )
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

    /// In a narrow page: one pill for everything that waits, in the colours of
    /// the first of them.
    fn cockpit_counts_folded(shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let says = match shown.queue.len() {
            0 => return Self::cockpit_all_clear(cx),
            1 => "1 session needs you. Show it".to_owned(),
            count => format!("{count} sessions need you. Show the first"),
        };
        let first = shown
            .queue
            .first()
            .map_or(Need::Request, |first| first.need);
        design::tone_pill_button(
            "code-cockpit-counts",
            standing(first),
            Need::Request.count_label(),
            Some(shown.queue.len()),
            cx,
        )
        .accessibility_label(says.clone())
        .tooltip(says)
        .on_click(cx.listener(|view, _, window, cx| {
            view.cockpit_feed(Input::Head, window, cx);
        }))
        .into_any_element()
    }

    fn cockpit_all_clear(cx: &App) -> AnyElement {
        design::tone_pill(
            "code-cockpit-all-clear",
            design::Standing::Ready,
            "All clear",
            None,
            cx,
        )
        .aria_label("All clear: no session needs you")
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
                .pl(t.cockpit.band_pad)
                .pr(t.cockpit.inset)
                .py(t.space.compact)
                .sovra_surface(Surface::Chrome, cx)
                .child(design::state_mark(design::Standing::Needs))
                .child(
                    div()
                        .id("code-cockpit-outside")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(words.clone())
                        .min_w_0()
                        .flex_1()
                        .whitespace_normal()
                        .sovra_text(TextRole::Small, cx)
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
