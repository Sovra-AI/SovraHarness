//! The first level only needs counts. Avoid constructing a title, description
//! and branch for every saved conversation until somebody opens a provider.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Providers,
    One(&'static str),
    All,
}

impl Scope {
    pub(super) fn includes(self, name: &str) -> bool {
        match self {
            Self::One(selected) => name == selected,
            Self::Providers | Self::All => true,
        }
    }
}

impl View {
    pub(in crate::code_view) fn back_to_providers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<CodeView>,
    ) -> bool {
        if self.scope == Scope::Providers
            && self.filter == Filter::All
            && self.search.read(cx).value().is_empty()
        {
            return false;
        }
        self.clear(window, cx);
        true
    }
}

pub(super) fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

#[derive(Default)]
pub(super) struct Stats {
    sessions: usize,
    subagents: usize,
    waiting: usize,
    working: usize,
    saved: usize,
}

type Directory = BTreeMap<&'static str, Stats>;

pub(super) fn counts(managed: &[SessionRow], groups: &[family::Family<'_>]) -> Directory {
    let mut directory = Directory::new();
    for row in managed {
        let stats = directory.entry(row.provider).or_default();
        stats.sessions += 1;
        stats.subagents += row.subagents;
        stats.saved += usize::from(row.archived);
        if !row.archived {
            if row.interruption.is_some() || row.state == AgentState::NeedsYou {
                stats.waiting += 1;
            } else if row.state == AgentState::Working {
                stats.working += 1;
            }
        }
    }
    for group in groups {
        let stats = directory
            .entry(family::external_provider(group.root))
            .or_default();
        let main = usize::from(!group.unlinked);
        stats.sessions += main;
        stats.subagents += group.members.len() - main;
        if group.members.iter().any(|a| a.needs_input()) {
            stats.waiting += 1;
        } else if group
            .members
            .iter()
            .any(|a| !a.saved && a.activity.as_deref() == Some("Working"))
        {
            stats.working += 1;
        } else if group.saved() {
            stats.saved += main;
        }
    }
    directory
}

pub(super) fn summary(sessions: usize, subagents: usize, saved: usize) -> String {
    let mut parts = Vec::new();
    if sessions != 0 && sessions == saved {
        parts.push(count(sessions, "saved session"));
    } else if sessions != 0 {
        parts.push(count(sessions, "session"));
    }
    if subagents != 0 {
        parts.push(count(subagents, "subagent"));
    }
    if saved != 0 && saved < sessions {
        parts.push(format!("{saved} saved"));
    }
    parts.join(" · ")
}

impl Stats {
    fn summary(&self) -> String {
        summary(self.sessions, self.subagents, self.saved)
    }

    fn activity(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.waiting > 0 {
            parts.push(if self.waiting == 1 {
                "1 needs you".into()
            } else {
                format!("{} need you", self.waiting)
            });
        }
        if self.working > 0 {
            parts.push(format!("{} working", self.working));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// Stable markers make a returning person's tool easy to spot even if a
/// different provider has a request today. Always show the full name too.
fn marker(name: &str, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let (letters, index) = match name {
        "Codex" => ("CX", 0),
        "Claude Code" => ("CC", 1),
        "OpenRouter" => ("OR", 2),
        "Grok" => ("G", 3),
        "Google Antigravity" => ("AG", 4),
        "OpenCode" => ("OC", 5),
        _ => ("", 0),
    };
    let color = if letters.is_empty() {
        t.tiles.neutral
    } else {
        t.tiles.categories[index]
    };
    h_flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(t.layout.icon_tile)
        .bg(color.background)
        .rounded(t.radius.card)
        .sovra_text(TextRole::Caption, cx)
        .text_color(color.foreground)
        .when_else(
            letters.is_empty(),
            |tile| tile.child(Icon::new(IconName::Bot).small()),
            |tile| tile.child(letters),
        )
        .into_any_element()
}

impl CodeView {
    pub(super) fn provider_directory(counts: &Directory, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut directory = v_flex()
            .id("code-provider-directory")
            .test_support()
            .role(Role::Group)
            .aria_label("Sessions by provider")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("By provider"),
                    )
                    .child(
                        design::button("code-providers-all", "View all sessions", cx)
                            .small()
                            .ghost()
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.overview.scope = Scope::All;
                                view.overview.reset();
                                view.focus.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            );
        let mut sorted = counts.iter().collect::<Vec<_>>();
        sorted.sort_by_key(|(_, stats)| {
            (
                stats.waiting == 0,
                stats.working == 0,
                stats.saved == stats.sessions,
            )
        });
        for (&name, stats) in sorted {
            let summary = stats.summary();
            let activity = stats.activity();
            let color = t.tiles.categories[usize::from(stats.waiting != 0)];
            let label = format!(
                "Open {name}. {summary}{}",
                activity
                    .as_ref()
                    .map_or_else(String::new, |s| format!(". {s}"))
            );
            let row = h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(marker(name, cx))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .items_center()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .items_start()
                                .flex_basis(t.layout.card_min_width)
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .sovra_text(TextRole::SectionTitle, cx)
                                        .whitespace_normal()
                                        .child(name),
                                )
                                .child(caption(summary, cx).whitespace_normal()),
                        )
                        .children(activity.map(|text| {
                            div()
                                .min_w_0()
                                .max_w_full()
                                .sovra_text(TextRole::Caption, cx)
                                .whitespace_normal()
                                .text_color(color.foreground)
                                .bg(color.background)
                                .px(t.space.small)
                                .py(t.space.compact)
                                .rounded(t.radius.pill)
                                .child(text)
                        })),
                )
                .child(
                    Icon::new(IconName::ChevronRight)
                        .small()
                        .flex_shrink_0()
                        .text_color(t.text_secondary),
                );
            directory = directory.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .sovra_surface(Surface::Matte, cx)
                    .rounded(t.radius.card)
                    .child(
                        design::button(format!("code-provider-{name}"), "", cx)
                            .ghost()
                            .w_full()
                            .min_w_0()
                            .h_auto()
                            .p(t.space.medium)
                            .accessibility_label(label)
                            .child(row)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.overview.scope = Scope::One(name);
                                view.overview.reset();
                                view.focus.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            );
        }
        directory.into_any_element()
    }

    pub(super) fn provider_heading(
        &self,
        counts: &Directory,
        rows: &[Session<'_>],
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let sole = counts.len() == 1;
        let name = match self.overview.scope {
            Scope::One(name) => name,
            Scope::Providers if sole => counts.keys().next().copied().unwrap_or_default(),
            Scope::All | Scope::Providers => "All providers",
        };
        let mut title = name.to_owned();
        let sessions = rows.iter().filter(|row| !row.unlinked).count();
        let unlinked: usize = rows
            .iter()
            .filter(|row| row.unlinked)
            .map(|row| row.count)
            .sum();
        if sessions > 0 || unlinked == 0 {
            title.push_str(" · ");
            title.push_str(&count(sessions, "session"));
        }
        if unlinked > 0 {
            title.push_str(" · ");
            title.push_str(&count(unlinked, "unlinked subagent"));
        }
        h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .flex_wrap()
            .gap(t.space.small)
            .when(!sole || self.overview.scope != Scope::Providers, |header| {
                header.child(
                    design::button("code-providers-back", "Providers", cx)
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .accessibility_label("Back to providers")
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.overview.back_to_providers(window, cx);
                            view.focus.focus(window, cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id("code-provider-heading")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(title),
            )
            .into_any_element()
    }
}
