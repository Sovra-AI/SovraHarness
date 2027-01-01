//! One link, opened: what it says, the wording it comes from, when it was true,
//! what it took the place of, and where to go on from it.

use super::{date, folder_of, name_of, sentence, stated_date, status, told};
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::knowledge_view::parts::{file_name, joining};
use crate::projects_view::parts;
use crate::shell::Shell;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::file_index::automatic::BY_ITSELF;
use sovra_core::file_index::graph::{
    GraphDirection, GraphEndpoint, GraphPage, GraphQuery, GraphRelation, GraphSource,
};
use std::collections::BTreeSet;

pub(super) fn render(
    shell: &Shell,
    page: &GraphPage,
    link: &GraphRelation,
    beside: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let words = sentence(page, link);
    let title = div()
        .id("knowledge-relationship-title")
        .test_support()
        .role(Role::Heading)
        .aria_label(words.clone())
        .flex_1()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Title, cx)
        .child(design::paragraph(words.clone()));
    // Beside the list it is closed; in the place of the list it leads back to it.
    let head = if beside {
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(title)
            .child(design::in_sight(
                design::quiet_icon_button(
                    "knowledge-relationship-back",
                    IconName::X,
                    "Close details",
                    cx,
                )
                .flex_shrink_0()
                .on_click(cx.listener(|shell, _, _, cx| shell.close_link(cx))),
            ))
            .into_any_element()
    } else {
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(design::in_sight(
                design::quiet_button(
                    "knowledge-relationship-back",
                    Some(IconName::ChevronLeft),
                    "All links",
                    None,
                    cx,
                )
                .mx_0()
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.close_link(cx);
                    shell.back_to_top_of(crate::knowledge_view::KnowledgePlace::Map);
                })),
            ))
            .child(title.w_full())
            .into_any_element()
    };
    v_flex()
        .id("knowledge-relationship")
        .test_support()
        .role(Role::Group)
        .aria_label(words)
        // What holds the keyboard when a button in it goes away.
        .focusable()
        .relative()
        .min_w_0()
        .gap(t.space.medium)
        .map(|panel| {
            if beside {
                panel
                    .w(t.layout.detail_width)
                    .flex_shrink_0()
                    .p(t.space.medium)
                    .rounded(t.radius.card)
                    .sovra_surface(Surface::Subtle, cx)
            } else {
                panel.w_full()
            }
        })
        .child(head)
        .child(says(link, cx))
        .child(where_from(shell, page, link, cx))
        .child(facts(shell, page, link, cx))
        .child(go_on(page, link, cx))
        // The line that was pressed may be far down a long list.
        .when(beside, |panel| {
            panel.child(design::library::comes_into_sight(
                SharedString::from(format!("knowledge-opened-{}", link.id)),
                [&shell.knowledge_scroll],
            ))
        })
        .into_any_element()
}

/// The words it was read from, or a helper put it in.
fn says(link: &GraphRelation, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let quote = SharedString::from(format!("“{}”", link.statement));
    div()
        .id("knowledge-relationship-quote")
        .test_support()
        .role(Role::Note)
        .aria_label(quote.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .text_color(t.text_secondary)
        .child(design::paragraph(quote))
}

fn small_title(words: &'static str, cx: &Context<Shell>) -> impl IntoElement + use<> {
    div()
        .id(words)
        .test_support()
        .role(Role::Heading)
        .aria_label(words)
        .sovra_text(TextRole::SectionTitle, cx)
        .child(words)
}

/// One thing that is known about the link, under what it is called.
fn fact(
    id: &'static str,
    label: &'static str,
    value: impl Into<SharedString>,
    cx: &Context<Shell>,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
    let t = design::tokens(cx);
    let value = value.into();
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(format!("{label}: {value}"))
        .w_full()
        .min_w_0()
        .child(
            div()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(label),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(value)),
        )
}

fn facts(
    shell: &Shell,
    page: &GraphPage,
    link: &GraphRelation,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let zone = shell.state.local_zone_or_utc();
    let known = status(link);
    let when = match &link.basis.valid_time {
        Some(time) if time.from.is_some() || time.until.is_some() => format!(
            "From {} until {}",
            time.from
                .map_or_else(|| "a day the file does not say".into(), stated_date),
            time.until.map_or_else(|| "now".into(), stated_date)
        ),
        _ => "The file does not say.".into(),
    };
    let saved = date(link.basis.recorded_at, &zone);
    let saved = match &link.origin {
        Some(origin) if origin.agent == BY_ITSELF => {
            format!("{saved}, by Sovra while it read the file")
        }
        Some(origin) => format!("{saved}, by {}", origin.agent),
        None => saved,
    };
    let mut facts = v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            fact(
                "knowledge-relationship-status",
                "How Sovra knows",
                known.clone(),
                cx,
            )
            .aria_label(known),
        )
        .child(fact(
            "knowledge-relationship-valid",
            "When it was true",
            when,
            cx,
        ));
    if let Some(sure) = link.basis.confidence {
        facts = facts.child(fact(
            "knowledge-relationship-confidence",
            "How sure",
            format!("{:.0}%, which is an estimate", sure.value() * 100.),
            cx,
        ));
    }
    facts = facts.child(fact("knowledge-relationship-saved", "Saved", saved, cx));
    if let Some(at) = link.expired_at {
        facts = facts.child(fact(
            "knowledge-relationship-replaced",
            "Replaced",
            date(at, &zone),
            cx,
        ));
    }
    if let Some(earlier) = &link.replaces {
        let before = page.relations.iter().find(|one| one.id == *earlier);
        facts = facts.child(fact(
            "knowledge-relationship-before",
            "What it replaced",
            before.map_or_else(
                || "An earlier link, which is kept.".into(),
                |one| sentence(page, one),
            ),
            cx,
        ));
        if before.is_none()
            && let GraphEndpoint::Entity(thing) = &link.subject
        {
            let query = GraphQuery {
                entity_id: Some(thing.clone()),
                relation: Some(link.relation.clone()),
                include_superseded: true,
                ..GraphQuery::default()
            };
            facts = facts.child(
                h_flex().child(design::in_sight(
                    design::text_button(
                        "knowledge-relationship-earlier",
                        "Show both in the list",
                        cx,
                    )
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.clear_link_words(window, cx);
                        shell.browse_file_knowledge(query.clone(), true, cx);
                    })),
                )),
            );
        }
    }
    facts
}

/// The files behind the link. Its own, and the ones the two things are known from.
fn where_from(
    shell: &Shell,
    page: &GraphPage,
    link: &GraphRelation,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut ids = BTreeSet::from_iter(link.evidence.iter().copied());
    for end in [&link.subject, &link.object] {
        match end {
            GraphEndpoint::Source(id) => {
                ids.insert(*id);
            }
            GraphEndpoint::Entity(id) => {
                if let Some(thing) = page.entities.iter().find(|one| one.id == *id) {
                    ids.extend(thing.evidence.iter().copied());
                }
            }
        }
    }
    let sources = ids
        .into_iter()
        .filter_map(|id| page.sources.iter().find(|source| source.id == id))
        .enumerate()
        .map(|(index, source)| one_source(shell, index, source, cx))
        .collect::<Vec<_>>();
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(small_title("Where this comes from", cx))
        .children(sources)
}

fn one_source(
    shell: &Shell,
    index: usize,
    source: &GraphSource,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let browser = &shell.file_index.state.knowledge_browser;
    let id = source.id;
    let open = browser.evidence_id == Some(id);
    let lines = if source.start_line == source.end_line {
        format!("Line {}", source.start_line)
    } else {
        format!("Lines {} to {}", source.start_line, source.end_line)
    };
    let folder = folder_of(&shell.file_index.state, &source.reference, &source.path);
    let lines = if folder.is_empty() {
        lines
    } else {
        format!("In {folder}. {lines}")
    };
    let about = SharedString::from(if source.current {
        lines
    } else {
        format!("{lines}. The file has changed since.")
    });
    let read = design::text_button(
        ("knowledge-read-evidence", index),
        if open { "Hide" } else { "Read" },
        cx,
    )
    .flex_shrink_0()
    .toggled(open)
    .accessibility_label(if open {
        "Hide the wording".to_owned()
    } else {
        format!("Read the wording in {}", file_name(&source.path))
    })
    .on_click(cx.listener(move |shell, _, _, cx| {
        if open {
            shell.file_index.state.knowledge_browser.close_evidence();
            cx.notify();
        } else {
            shell.read_link_wording(id, cx);
        }
    }));
    v_flex()
        .id(("knowledge-source-row", index))
        .test_support()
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
                    Icon::new(IconName::FileText)
                        .small()
                        .flex_shrink_0()
                        .mt(t.space.hair)
                        .text_color(t.text_secondary),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id(("knowledge-source-path", index))
                                .test_support()
                                .role(Role::Note)
                                // The whole path is read out; a person sees the name.
                                .aria_label(source.path.clone())
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(design::paragraph(file_name(&source.path))),
                        )
                        .child(
                            div()
                                .id(("knowledge-source-meta", index))
                                .test_support()
                                .role(Role::Note)
                                .aria_label(about.clone())
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Detail, cx)
                                .text_color(t.text_secondary)
                                .child(design::paragraph(about)),
                        ),
                )
                .child(design::in_sight(read)),
        )
        .children(open.then(|| wording(shell, id, &source.path, cx)))
}

/// The wording itself, with the folders it lies in.
fn wording(shell: &Shell, id: u64, path: &str, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let browser = &shell.file_index.state.knowledge_browser;
    if let Some(error) = &browser.evidence_error {
        return parts::problem(
            "knowledge-evidence-error",
            error.clone(),
            Some(
                design::calm_button("knowledge-evidence-retry", "Try again", cx)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.read_link_wording(id, cx)))
                    .into_any_element(),
            ),
            cx,
        );
    }
    let Some(evidence) = &browser.evidence else {
        return told("knowledge-evidence-loading", "Reading the wording…", cx);
    };
    let mut about = vec![format!("In {path}.")];
    if !evidence.source.current {
        about.push("This is what it said then. The file has changed since, or is gone.".into());
    }
    about.extend(evidence.passage.note.clone());
    // One shared string for the label and the words: one copy per draw, not two.
    let words = SharedString::from(&evidence.passage.text);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            div()
                .id("knowledge-evidence-text")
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
            "knowledge-evidence-about",
            about.join(" "),
            cx,
        ))
        .into_any_element()
}

/// Everything else that is linked with one of the two things.
fn go_on(
    page: &GraphPage,
    link: &GraphRelation,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let way = |id: ElementId, words: String, cx: &Context<Shell>| {
        design::quiet_button(id, None, words, Some(IconName::ChevronRight), cx).mx_0()
    };
    let mut ways = v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.compact);
    for (index, end) in [&link.subject, &link.object].into_iter().enumerate() {
        let GraphEndpoint::Entity(id) = end else {
            continue;
        };
        let id = id.clone();
        ways = ways.child(design::in_sight(
            way(
                ("knowledge-follow-subject", index).into(),
                format!("Everything about {}", name_of(page, end)),
                cx,
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.clear_link_words(window, cx);
                let query = GraphQuery {
                    entity_id: Some(id.clone()),
                    text: None,
                    relation: None,
                    before: None,
                    direction: GraphDirection::Either,
                    hops: 1,
                    ..shell.file_index.state.knowledge_browser.query.clone()
                };
                shell.browse_file_knowledge(query, true, cx);
            })),
        ));
    }
    if let GraphEndpoint::Entity(id) = &link.subject {
        let id = id.clone();
        let kind = link.relation.clone();
        ways = ways.child(design::in_sight(
            way(
                "knowledge-follow-predicate".into(),
                format!("Follow “{}” further", joining(&kind)),
                cx,
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.clear_link_words(window, cx);
                let query = GraphQuery {
                    entity_id: Some(id.clone()),
                    direction: GraphDirection::Outgoing,
                    relation: Some(kind.clone()),
                    hops: 2,
                    text: None,
                    before: None,
                    ..shell.file_index.state.knowledge_browser.query.clone()
                };
                shell.browse_file_knowledge(query, true, cx);
            })),
        ));
    }
    ways
}

impl Shell {
    fn read_link_wording(&mut self, id: u64, cx: &mut Context<Self>) {
        // The list on screen may still be the one before; its files are not known yet.
        if let Some(command) = self.file_index.state.knowledge_browser.read_evidence(id) {
            self.index_command(command, cx);
        }
    }
}
