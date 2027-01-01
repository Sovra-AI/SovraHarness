//! Small shared pieces of the **Map** place: a part that folds away, words that
//! are read and not pressed, and the plain names of what Sovra finds in files.
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::{
    file_index::{
        graph::{EntityKind, RelationKind},
        ontology::group_digits,
    },
    knowledge_analysis::FindingKind,
};

use crate::design::{self, SovraStyled as _, TextRole};

/// The line that opens a part of the page and folds it away again. `aside` is
/// the little that is worth knowing while it is folded.
pub(crate) fn fold(
    id: &'static str,
    title: &'static str,
    aside: Option<SharedString>,
    open: bool,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    let spoken = aside
        .as_ref()
        .map_or_else(|| title.to_owned(), |aside| format!("{title}. {aside}"));
    design::button(id, "", cx)
        .ghost()
        .w_full()
        .h_auto()
        .justify_start()
        .px(t.space.small)
        .py(t.space.snug)
        .accessibility_label(spoken)
        .toggled(open)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .small()
                    .flex_shrink_0()
                    .text_color(t.text_secondary),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_left()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(title),
                        )
                        .children(aside.map(|aside| {
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_left()
                                .sovra_text(TextRole::Detail, cx)
                                .text_color(t.text_secondary)
                                .child(aside)
                        })),
                ),
        )
}

/// What lies under an open [`fold`], in line with its title.
pub(crate) fn inside(
    id: &'static str,
    title: &'static str,
    cx: &App,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(title)
        // What holds the keyboard when a line in it goes away.
        .focusable()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .px(t.space.small)
        .pb(t.space.small)
}

/// Names with how many there are of each, as words in one paragraph. Nothing
/// here can be pressed, so nothing here looks like a button.
pub(crate) fn names(
    id: &'static str,
    label: &'static str,
    items: &[(String, Option<u64>)],
    cx: &App,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let words: SharedString = items
        .iter()
        .map(|(name, count)| match count {
            Some(count) => format!("{name} {}", group_digits(*count)),
            None => name.clone(),
        })
        .collect::<Vec<_>>()
        .join(" · ")
        .into();
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(format!("{label}: {words}"))
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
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
                .child(design::paragraph(words)),
        )
}

/// The words between the two things a link joins: "Mia *works at* The Print
/// Room". A kind that a file named itself is read as the file wrote it.
pub(crate) fn joining(kind: &RelationKind) -> String {
    match kind {
        RelationKind::GroundedIn => "comes from".into(),
        RelationKind::PartOf => "is part of".into(),
        RelationKind::About => "is about".into(),
        RelationKind::ForProject => "is for".into(),
        RelationKind::DependsOn => "depends on".into(),
        RelationKind::RelatedTo => "goes together with".into(),
        RelationKind::Revises => "is a newer version of".into(),
        RelationKind::IsA => "is a".into(),
        RelationKind::Property(_) => kind.display_name(),
    }
}

/// The picture that stands for a kind of thing.
pub(crate) fn thing_icon(kind: &EntityKind) -> IconName {
    match kind {
        EntityKind::Document | EntityKind::Section => IconName::FileText,
        EntityKind::Topic => IconName::Hash,
        EntityKind::Person => IconName::User,
        EntityKind::Organization => IconName::Building2,
        EntityKind::Project => IconName::FolderKanban,
        EntityKind::Task => IconName::ListChecks,
        EntityKind::Category => IconName::Tag,
        EntityKind::Literal => IconName::Quote,
        EntityKind::Domain(_) => IconName::Shapes,
    }
}

/// The last part of a path: a person knows a file by its name.
pub(crate) fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
        .to_owned()
}

/// What a kind of finding is called on the page, its picture, and what it means.
pub(crate) fn finding_words(kind: FindingKind) -> (&'static str, IconName, &'static str) {
    match kind {
        FindingKind::Relation => (
            "How things connect",
            IconName::Workflow,
            "Sentences and table rows that say how two things belong together.",
        ),
        FindingKind::Measurement => (
            "Measurements",
            IconName::Scale,
            "Weights, lengths, temperatures and other amounts, in units that can be compared.",
        ),
        FindingKind::Chronology => (
            "Dates & times",
            IconName::Calendar,
            "Dated readings grouped by day, hour or minute.",
        ),
        FindingKind::Profile => (
            "Tables",
            IconName::Table,
            "What kind of table a file holds and how complete it is.",
        ),
        FindingKind::Morphology => (
            "Word forms and shapes",
            IconName::PenLine,
            "Words matched by their root, so “notes” also finds “note”, and shapes found in simple black-and-white pictures.",
        ),
        FindingKind::Topology => (
            "Patterns in numbers",
            IconName::TrendingUp,
            "Groups and loops in columns of coordinates.",
        ),
        FindingKind::Coverage => (
            "What could not be read",
            IconName::Info,
            "Where a file was too large or too unclear to read all of it.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_link_reads_as_a_sentence_between_two_things() {
        for kind in RelationKind::BUILT_INS {
            let words = joining(kind);
            assert!(
                !words.is_empty() && !words.contains('_') && !words.contains("grounded"),
                "{kind:?} reads “{words}”"
            );
        }
        assert_eq!(joining(&RelationKind::GroundedIn), "comes from");
    }

    #[test]
    fn a_file_is_called_by_its_name() {
        assert_eq!(file_name("Garden/plan/brief.md"), "brief.md");
        assert_eq!(file_name("C:\\Garden\\brief.md"), "brief.md");
        assert_eq!(file_name("Garden/plan/"), "plan");
        assert_eq!(file_name(""), "");
    }
}
