//! What Sovra can recognise: the ways things are linked, and the kinds of
//! things, files and parts of life it sorts by. Folded away until asked for.
//! Choosing a way things are linked shows only those links.
use super::parts::{fold, inside, joining, names};
use super::*;
use sovra_core::file_index::{
    graph::{EntityKind, RelationKind},
    ontology::{AREAS, KINDS},
};

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    const TITLE: &str = "What Sovra can recognise";
    let t = design::tokens(cx);
    let open = shell.knowledge_vocabulary_open;
    let part = v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(design::in_sight(
            fold(
                "knowledge-taxonomy",
                TITLE,
                (!open).then(|| "Ways things are linked, and kinds of things and files".into()),
                open,
                cx,
            )
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.knowledge_vocabulary_open = !shell.knowledge_vocabulary_open;
                cx.notify();
            })),
        ));
    if !open {
        return part;
    }
    let discovered = shell
        .file_index
        .state
        .discoveries
        .as_ref()
        .and_then(|r| r.as_ref().ok());
    // Kinds a file named itself, such as "grown by" between a product and a grower.
    let mut custom: Vec<&RelationKind> = discovered
        .into_iter()
        .flat_map(|r| &r.predicates)
        .map(|(kind, _)| kind)
        .filter(|kind| matches!(kind, RelationKind::Property(_)))
        .collect();
    if let Some(page) = &shell.file_index.state.knowledge_browser.page {
        for edge in &page.relations {
            if matches!(edge.relation, RelationKind::Property(_))
                && !custom.contains(&&edge.relation)
            {
                custom.push(&edge.relation);
            }
        }
    }
    let ways = RelationKind::BUILT_INS
        .iter()
        .chain(custom)
        .enumerate()
        .map(|(index, kind)| way(index, kind, shell, cx))
        .collect::<Vec<_>>();
    let plain = |labels: Vec<String>| labels.into_iter().map(|l| (l, None)).collect::<Vec<_>>();
    let things = plain(
        EntityKind::BUILT_INS
            .iter()
            .chain(
                discovered
                    .into_iter()
                    .flat_map(|r| &r.subjects)
                    .map(|(kind, _)| kind)
                    .filter(|kind| matches!(kind, EntityKind::Domain(_))),
            )
            .map(EntityKind::display_name)
            .collect(),
    );
    let files = plain(KINDS.iter().map(|k| k.pref_label.to_owned()).collect());
    let areas = plain(AREAS.iter().map(|a| a.pref_label.to_owned()).collect());
    part.child(
        inside("knowledge-recognise", TITLE, cx)
            .child(
                v_flex()
                    .id("knowledge-recognise-links")
                    .test_support()
                    .role(gpui_kit::Role::Group)
                    .aria_label("Ways things are linked. Choose one to see only those links.")
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(t.text_secondary)
                            .child("Ways things are linked. Choose one to see only those links."),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .gap(t.space.hair)
                            .children(ways),
                    ),
            )
            .child(names(
                "knowledge-entity-types",
                "Kinds of things",
                &things,
                cx,
            ))
            .child(names("knowledge-file-types", "Kinds of files", &files, cx))
            .child(names("knowledge-life-areas", "Parts of life", &areas, cx)),
    )
}

/// One way things are linked. Pressing it leaves this part open: the line over
/// the links comes into sight and says what is listed now.
fn way(
    index: usize,
    kind: &RelationKind,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let relation = kind.clone();
    let words = match kind {
        RelationKind::Property(property) => format!(
            "{}: {} and {}",
            kind.display_name(),
            property.subject.display_name(),
            property.object.display_name()
        ),
        _ => joining(kind),
    };
    let chosen = shell
        .file_index
        .state
        .knowledge_browser
        .query
        .relation
        .as_ref()
        == Some(kind);
    design::in_sight(
        design::library::tab(("knowledge-predicate", index), words, chosen, cx)
            .max_w_full()
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.filter_by_relationship_type(relation.clone(), window, cx);
            })),
    )
}
