//! Suggestions from a file that wait for a person's answer: each is one
//! sentence, the wording it was read from, and **Yes** or **No**. A helper
//! cannot answer for them.

use crate::{
    design::{self, SovraStyled as _, Surface, TextRole},
    file_index_view::knowledge::{folder_of, stated_date},
    knowledge_view::parts::{file_name, joining},
    projects_view::parts,
    shell::Shell,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Disableable as _, button::Button, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    div, prelude::FluentBuilder as _,
};
use sovra_core::file_index::{
    IndexCommand, IndexPassage, IndexState,
    graph::{
        ANSWERED_ALREADY, DraftEndpoint, GraphEndpoint, GraphRelation, KnowledgeProposal,
        RelationDraft, SOURCE_CHANGED,
    },
};
use time::OffsetDateTime;

/// Wording longer than this is cut on the card. All of it is under **More
/// about this**, so that nobody says yes to something they could not read.
const LONG: usize = 480;
/// How many places in the files a card shows by itself.
const PLACES: usize = 2;

fn date(value: Option<u64>) -> String {
    value
        .and_then(|v| i64::try_from(v).ok())
        .and_then(|v| OffsetDateTime::from_unix_timestamp(v).ok())
        .map_or_else(
            || "Unknown".into(),
            |dt| {
                let month = match dt.month() {
                    time::Month::January => "Jan",
                    time::Month::February => "Feb",
                    time::Month::March => "Mar",
                    time::Month::April => "Apr",
                    time::Month::May => "May",
                    time::Month::June => "Jun",
                    time::Month::July => "Jul",
                    time::Month::August => "Aug",
                    time::Month::September => "Sep",
                    time::Month::October => "Oct",
                    time::Month::November => "Nov",
                    time::Month::December => "Dec",
                };
                format!(
                    "{} {} {}, {:02}:{:02} UTC",
                    dt.day(),
                    month,
                    dt.year(),
                    dt.hour(),
                    dt.minute()
                )
            },
        )
}

/// What was done with the last answer, in words of this page.
enum Done {
    Saved,
    Left,
    /// There was nothing left to answer, so nothing has to be done again.
    Before,
    /// It is said on the suggestion itself, where only **No** is left.
    Changed,
    Failed(String),
}

fn done(notice: &str) -> Done {
    if notice.starts_with("Relationship proposal saved") {
        Done::Saved
    } else if notice.starts_with("Relationship proposal rejected") {
        Done::Left
    } else if notice == ANSWERED_ALREADY {
        Done::Before
    } else if notice == SOURCE_CHANGED {
        Done::Changed
    } else {
        Done::Failed(notice.to_owned())
    }
}

pub(crate) fn render(state: &IndexState, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let told = state
        .knowledge_review_notice
        .as_deref()
        .and_then(|notice| match done(notice) {
            Done::Saved => Some(quiet_line(
                "knowledge-review-status",
                "Saved. You find it under Map.",
                cx,
            )),
            Done::Left => Some(quiet_line("knowledge-review-status", "Not saved.", cx)),
            Done::Before => Some(quiet_line("knowledge-review-status", ANSWERED_ALREADY, cx)),
            Done::Changed => None,
            Done::Failed(error) => Some(parts::problem(
                "knowledge-review-status",
                format!("{error} Your answer was not taken in. Please give it again."),
                None,
                cx,
            )),
        });
    v_flex()
        .id("knowledge-review")
        .test_support()
        .role(Role::Group)
        .aria_label("Suggestions from your files")
        // What holds the keyboard when the answered one goes, so that the next
        // press of Tab comes to the one after it.
        .focusable()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .children(told)
        .when(!state.knowledge_pending.is_empty(), |panel| {
            panel.child(parts::caption(
                "knowledge-review-about",
                "A helper read these in your files. Say yes to what is right.",
                cx,
            ))
        })
        .children(
            state
                .knowledge_pending
                .iter()
                .map(|proposal| card(state, proposal, cx)),
        )
}

/// A line that is read out when it comes.
fn quiet_line(id: &'static str, words: &'static str, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    design::announced(
        div()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(words),
    )
    .w_full()
    .min_w_0()
    .whitespace_normal()
    .sovra_text(TextRole::Detail, cx)
    .text_color(t.text_secondary)
    .child(words)
    .into_any_element()
}

/// What a suggestion calls one of its two things, or the name of the file.
fn name_of(proposal: &KnowledgeProposal, end: &DraftEndpoint) -> String {
    match end {
        DraftEndpoint::New(id) => proposal
            .draft
            .entities
            .iter()
            .find(|one| one.local_id == *id)
            .map(|one| one.label.clone()),
        DraftEndpoint::Entity(id) => saved_name(proposal, id),
        DraftEndpoint::Source(index) => proposal
            .sources
            .get(usize::from(*index))
            .map(|source| file_name(&source.path)),
    }
    .unwrap_or_else(|| "something Sovra cannot show".into())
}

fn saved_name(proposal: &KnowledgeProposal, id: &str) -> Option<String> {
    proposal
        .existing_entities
        .iter()
        .find(|one| one.id == id)
        .map(|one| one.label.clone())
}

/// "Mia works at The Print Room".
fn sentence(proposal: &KnowledgeProposal, link: &RelationDraft) -> String {
    format!(
        "{} {} {}",
        name_of(proposal, &link.subject),
        joining(&link.relation),
        name_of(proposal, &link.object)
    )
}

fn saved_sentence(proposal: &KnowledgeProposal, link: &GraphRelation) -> String {
    let name = |end: &GraphEndpoint| match end {
        GraphEndpoint::Entity(id) => {
            saved_name(proposal, id).unwrap_or_else(|| "something Sovra cannot show".into())
        }
        GraphEndpoint::Source(_) => "a file".into(),
    };
    format!(
        "{} {} {}",
        name(&link.subject),
        joining(&link.relation),
        name(&link.object)
    )
}

fn place(source: &IndexPassage) -> String {
    if source.start_line == source.end_line {
        format!("{}, line {}", file_name(&source.path), source.start_line)
    } else {
        format!(
            "{}, lines {} to {}",
            file_name(&source.path),
            source.start_line,
            source.end_line
        )
    }
}

/// [`place`], with the folder where the suggestion was read from more than one
/// file of that name.
fn place_apart(state: &IndexState, proposal: &KnowledgeProposal, source: &IndexPassage) -> String {
    let name = file_name(&source.path);
    let (root, file) = (&source.reference.root_id, &source.reference.file_id);
    let alike = proposal.sources.iter().any(|other| {
        (&other.reference.root_id, &other.reference.file_id) != (root, file)
            && file_name(&other.path) == name
    });
    let folder = folder_of(state, &source.reference, &source.path);
    if alike && !folder.is_empty() {
        format!("{}, in {folder}", place(source))
    } else {
        place(source)
    }
}

/// The wording as a card shows it, and whether that is all of it.
fn shortened(words: &str) -> (String, bool) {
    let words = words.trim();
    match words.char_indices().nth(LONG) {
        None => (words.to_owned(), true),
        Some((end, _)) => {
            let cut = &words[..end];
            // A word is not cut in the middle where there is a space to cut at.
            let cut = cut.rfind(char::is_whitespace).map_or(cut, |at| &cut[..at]);
            (format!("{}…", cut.trim_end()), false)
        }
    }
}

fn card(
    state: &IndexState,
    proposal: &KnowledgeProposal,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let id = proposal.id;
    let reviewing = state.knowledge_reviewing.contains(&id);
    // Yes can never work again for this one.
    let changed = state.knowledge_changed.contains(&id);
    let links = &proposal.draft.relations;
    let one = links.len() == 1;
    let sentences = links
        .iter()
        .map(|link| sentence(proposal, link))
        .collect::<Vec<_>>();
    let title = match sentences.first() {
        Some(only) if one => only.clone(),
        _ => proposal.draft.title.clone(),
    };
    let heading = div()
        .id(SharedString::from(format!("knowledge-proposal-title-{id}")))
        .test_support()
        .role(Role::Heading)
        .aria_label(title.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Title, cx)
        .child(design::paragraph(title.clone()));
    let said = links
        .iter()
        .enumerate()
        .map(|(index, link)| {
            let words = sentences[index].clone();
            // What is saved with it, when the helper put it in other words.
            let own = (!same_words(&link.statement, &words)).then(|| link.statement.clone());
            v_flex()
                .id(SharedString::from(format!(
                    "knowledge-relation-{id}-{index}"
                )))
                .test_support()
                .role(if one { Role::Group } else { Role::ListItem })
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .when(!one, |row| {
                    row.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(design::paragraph(words)),
                    )
                })
                .children(own.map(|own| {
                    let own = SharedString::from(format!("In the helper’s words: {own}"));
                    div()
                        .id(SharedString::from(format!(
                            "knowledge-relation-statement-{id}-{index}"
                        )))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(own.clone())
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(t.text_secondary)
                        .child(design::paragraph(own))
                }))
        })
        .collect::<Vec<_>>();
    let read = proposal
        .sources
        .iter()
        .take(PLACES)
        .enumerate()
        .map(|(index, source)| {
            let place = place_apart(state, proposal, source);
            wording(id, index, source, place, cx)
        })
        .collect::<Vec<_>>();
    let answer = |save: bool, words: &'static str, cx: &mut Context<Shell>| -> Button {
        let key = if save { "save" } else { "reject" };
        design::calm_button(
            SharedString::from(format!("{key}-knowledge-{id}")),
            words,
            cx,
        )
        .accessibility_label(format!("{words}: {title}"))
        .disabled(reviewing || (save && changed))
        .on_click(cx.listener(move |shell, _, _, cx| {
            if shell.file_index.state.begin_review(id) {
                shell.index_command(
                    IndexCommand::ReviewKnowledge {
                        proposal_id: id,
                        approve: save,
                    },
                    cx,
                );
            }
        }))
    };
    let yes = answer(
        true,
        if one {
            "Yes, save it"
        } else {
            "Yes, save them"
        },
        cx,
    );
    let no = answer(false, "No", cx);
    v_flex()
        .id(SharedString::from(format!("knowledge-proposal-{id}")))
        .test_support()
        .role(Role::Group)
        .aria_label(title.clone())
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Subtle, cx)
        .child(heading)
        .children(said)
        .children(read)
        .children(changed.then(|| {
            design::announced(
                div()
                    .id(SharedString::from(format!("knowledge-changed-{id}")))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(SOURCE_CHANGED),
            )
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Detail, cx)
            .child(design::paragraph(SOURCE_CHANGED))
        }))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(design::in_sight(yes))
                .child(design::in_sight(no))
                .when(reviewing, |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!("knowledge-answering-{id}")))
                            .test_support()
                            .role(Role::Status)
                            .aria_label("Taking in your answer")
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(t.text_secondary)
                            .child("Taking in your answer…"),
                    )
                }),
        )
        .child(MoreAbout {
            id,
            facts: facts(state, proposal),
        })
}

/// Whether two sentences say the same but for capitals and the full stop.
fn same_words(one: &str, other: &str) -> bool {
    let plain = |words: &str| words.trim().trim_end_matches(['.', '!']).to_lowercase();
    plain(one) == plain(other)
}

/// The words in the file, and where they stand.
fn wording(
    id: u64,
    index: usize,
    source: &IndexPassage,
    place: String,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (words, _) = shortened(&source.text);
    let words = SharedString::from(format!("“{words}”"));
    let place = SharedString::from(place);
    v_flex()
        .w_full()
        .min_w_0()
        .child(
            div()
                .id(SharedString::from(format!(
                    "knowledge-proposal-source-text-{id}-{index}"
                )))
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(design::paragraph(words)),
        )
        .child(
            div()
                .id(SharedString::from(format!(
                    "knowledge-proposal-source-meta-{id}-{index}"
                )))
                .test_support()
                .role(Role::Note)
                .aria_label(place.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(design::paragraph(place)),
        )
}

/// One thing that is under **More about this**: what it is, and the words.
#[derive(Debug, PartialEq, Eq)]
struct Fact {
    id: SharedString,
    label: SharedString,
    words: SharedString,
}

fn facts(state: &IndexState, proposal: &KnowledgeProposal) -> Vec<Fact> {
    let id = proposal.id;
    let mut facts = Vec::new();
    let mut add = |key: String, label: String, words: String| {
        facts.push(Fact {
            id: key.into(),
            label: label.into(),
            words: words.into(),
        });
    };
    add(
        format!("knowledge-proposal-by-{id}"),
        "Suggested by".into(),
        format!(
            "{}, {}. Nobody has checked it yet.",
            proposal.origin.agent,
            date(Some(proposal.created_at))
        ),
    );
    let links = &proposal.draft.relations;
    if links.len() == 1 {
        add(
            format!("knowledge-proposal-called-{id}"),
            "What the helper calls it".into(),
            proposal.draft.title.clone(),
        );
    }
    for (index, one) in proposal.draft.entities.iter().enumerate() {
        add(
            format!("knowledge-entity-{id}-{index}"),
            "New on the map".into(),
            format!("{} ({})", one.label, one.kind.display_name()),
        );
    }
    for (index, link) in links.iter().enumerate() {
        // With several things, each line says which one it is about.
        let about = |what: &str| {
            if links.len() == 1 {
                what.to_owned()
            } else {
                format!("{what}: {}", sentence(proposal, link))
            }
        };
        add(
            format!("knowledge-relation-meta-{id}-{index}"),
            about("How sure the helper is"),
            link.confidence.map_or_else(
                || "The helper did not say.".into(),
                |sure| format!("{:.0}%, which is an estimate.", sure.value() * 100.),
            ),
        );
        // One thing was read from everything that is named further down.
        if links.len() > 1 {
            let places = link
                .evidence
                .iter()
                .filter_map(|at| proposal.sources.get(usize::from(*at)))
                .map(|source| place_apart(state, proposal, source))
                .collect::<Vec<_>>();
            if !places.is_empty() {
                add(
                    format!("knowledge-relation-sources-{id}-{index}"),
                    about("Where the helper read it"),
                    places.join("\n"),
                );
            }
        }
        let time = link.valid_time.as_ref();
        let from = time.and_then(|time| time.from);
        let until = time.and_then(|time| time.until);
        add(
            format!("knowledge-relation-dates-{id}-{index}"),
            about("When it is true"),
            if from.is_none() && until.is_none() {
                "The file does not say.".into()
            } else {
                format!(
                    "From {} until {}.",
                    from.map_or_else(|| "a day the file does not say".into(), stated_date),
                    until.map_or_else(|| "now".into(), stated_date)
                )
            },
        );
        if let Some(old) = link
            .replaces
            .as_ref()
            .and_then(|id| proposal.replaced_relations.iter().find(|one| one.id == *id))
        {
            add(
                format!("knowledge-relation-supersedes-{id}-{index}"),
                about("What it takes the place of"),
                format!(
                    "{}. “{}” The earlier one is kept.",
                    saved_sentence(proposal, old),
                    old.statement
                ),
            );
        }
    }
    for (index, source) in proposal.sources.iter().enumerate() {
        let (_, whole) = shortened(&source.text);
        let mut words = format!("{}, in {}.", place(source), source.path);
        if let Some(note) = &source.note {
            words.push(' ');
            words.push_str(note);
        }
        if !whole || index >= PLACES {
            words.push_str("\n“");
            words.push_str(source.text.trim());
            words.push('”');
        }
        add(
            format!("knowledge-proposal-source-note-{id}-{index}"),
            "Where this comes from".into(),
            words,
        );
    }
    facts
}

/// The details of a suggestion, folded away. It keeps by itself whether it is
/// open, for as long as the suggestion is there.
#[derive(IntoElement)]
struct MoreAbout {
    id: u64,
    facts: Vec<Fact>,
}

impl RenderOnce for MoreAbout {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = design::tokens(cx);
        let id = self.id;
        let state = window.use_keyed_state(
            SharedString::from(format!("knowledge-more-open-{id}")),
            cx,
            |_, _| false,
        );
        let open = *state.read(cx);
        let fold = design::quiet_button(
            SharedString::from(format!("knowledge-more-{id}")),
            Some(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }),
            "More about this",
            None,
            cx,
        )
        .mx_0()
        .toggled(open)
        .on_click(move |_, _, cx| {
            state.update(cx, |open, cx| {
                *open = !*open;
                cx.notify();
            });
        });
        let facts = open.then(|| {
            self.facts
                .into_iter()
                .map(|fact| {
                    v_flex()
                        .id(fact.id)
                        .test_support()
                        .role(Role::Note)
                        .aria_label(format!("{}: {}", fact.label, fact.words))
                        .w_full()
                        .min_w_0()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Detail, cx)
                                .text_color(t.text_secondary)
                                .child(design::paragraph(fact.label)),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(design::paragraph(fact.words)),
                        )
                })
                .collect::<Vec<_>>()
        });
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(design::in_sight(fold))
            .children(facts.into_iter().flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
    use sovra_core::{
        Command, Event, NavTab,
        file_index::{IndexEvent, IndexProgress, IndexStatus, IndexedRoot},
        models::InterfaceScale,
    };
    use sovra_runtime::Client;

    fn reveal_review_button(window: &mut Window, id: &'static str, height: f32, cx: &mut App) {
        for _ in 0..100 {
            window.render_frame(cx);
            let item = window.find(id);
            let bounds = item.bounds();
            if item.visible() && bounds.bottom() <= px(height - 60.) && bounds.top() >= px(60.) {
                return;
            }
            let delta = if bounds.top() < px(60.) { 80. } else { -80. };
            window.scroll(
                "sovra-knowledge-view",
                ScrollDelta::Pixels(point(px(0.), px(delta))),
                cx,
            );
        }
        panic!("{id} must remain reachable by scrolling");
    }

    fn proposal() -> KnowledgeProposal {
        serde_json::from_value(serde_json::json!({
            "id":1,"state":"pending","created_at":100,"origin":{"session_id":"s","invocation_id":"i","agent":"File helper"},
            "draft":{"title":"Map the Orchid brief","evidence":[{"root_id":"root","file_id":"file","version_id":"v1","ordinal":0}],
                "entities":[{"local_id":"doc","kind":"document","label":"Orchid brief","evidence":[0]}],
                "relations":[{"subject":{"kind":"new","id":"doc"},"relation":"grounded_in","object":{"kind":"source","id":0},"statement":"This source represents the brief.","evidence":[0],"confidence":0.7}]},
            "sources":[{"reference":{"root_id":"root","file_id":"file","version_id":"v1","ordinal":0},"path":format!("notes/{}/brief.md", "long-folder/".repeat(12)),"text":"The Orchid brief proposes a garden.","start_line":1,"end_line":1,"mime_type":"text/markdown","note":"Extracted text only.","observed_at":100,"modified_at":null}],
            "existing_entities":[],"replaced_relations":[],"required_roots":["root"]
        })).unwrap()
    }

    #[gpui_kit::test]
    fn review_requires_click_and_remains_reachable_in_both_themes_and_sizes(
        cx: &mut TestAppContext,
    ) {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| crate::init(client, cx));
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                shell.update(cx, |shell, cx| {
                    shell
                        .file_index
                        .state
                        .apply(&IndexEvent::Roots(vec![IndexedRoot {
                            id: "root".into(),
                            path: "/chosen".into(),
                            status: IndexStatus::Ready,
                            progress: IndexProgress::default(),
                            issues: vec![],
                            completed_at: Some(100),
                            auto_refresh: false,
                            scan_options: sovra_core::file_index::ScanOptions::default(),
                            train_ok: false,
                        }]));
                    shell
                        .file_index
                        .state
                        .apply(&IndexEvent::KnowledgePending(vec![proposal()]));
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Waiting, cx);
                });
                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    Theme::change(mode, Some(window), cx);
                    window.render_frame(cx);
                    window.render_frame(cx);
                    for id in [
                        "knowledge-proposal-1",
                        "knowledge-relation-1-0",
                        "save-knowledge-1",
                        "reject-knowledge-1",
                        "knowledge-more-1",
                    ] {
                        let bounds = window.find(id).bounds();
                        assert!(
                            bounds.left() >= px(0.) && bounds.right() <= px(width),
                            "{id} at {scale}%: {bounds:?}"
                        );
                        assert!(bounds.size.height > px(0.));
                    }
                }
                assert!(
                    !std::iter::from_fn(|| commands.try_recv().ok()).any(|c| matches!(
                        c,
                        Command::FileIndex(IndexCommand::ReviewKnowledge { .. })
                    ))
                );
                assert_eq!(
                    window.find("knowledge-proposal-title-1").label(),
                    Some("Orchid brief comes from brief.md"),
                    "one suggestion is one sentence"
                );
                assert_eq!(
                    window.find("knowledge-proposal-source-text-1-0").label(),
                    Some("“The Orchid brief proposes a garden.”")
                );
                assert!(window.try_find("knowledge-relation-meta-1-0").is_none());
                reveal_review_button(window, "knowledge-more-1", height, cx);
                window.click("knowledge-more-1", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("knowledge-relation-meta-1-0").label(),
                    Some("How sure the helper is: 70%, which is an estimate."),
                    "the details are one press away"
                );
                reveal_review_button(window, "knowledge-more-1", height, cx);
                window.click("knowledge-more-1", cx);
                window.render_frame(cx);
                assert!(window.try_find("knowledge-relation-meta-1-0").is_none());
                let approve = scale != 200;
                let button = if approve {
                    "save-knowledge-1"
                } else {
                    "reject-knowledge-1"
                };
                reveal_review_button(window, button, height, cx);
                window.click(button, cx);
                assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|c| c
                    == Command::FileIndex(IndexCommand::ReviewKnowledge {
                        proposal_id: 1,
                        approve
                    })));
                assert!(
                    shell
                        .read(cx)
                        .file_index
                        .state
                        .knowledge_reviewing
                        .contains(&1)
                );
                window.render_frame(cx);
                reveal_review_button(window, "reject-knowledge-1", height, cx);
                window.click("reject-knowledge-1", cx);
                assert!(
                    !std::iter::from_fn(|| commands.try_recv().ok()).any(|c| matches!(
                        c,
                        Command::FileIndex(IndexCommand::ReviewKnowledge { .. })
                    ))
                );
            })
            .unwrap();
            let accepted = scale != 200;
            events
                .send_blocking(Event::FileIndex(IndexEvent::KnowledgeReviewed {
                    proposal_id: 1,
                    accepted,
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let status = window.find("knowledge-review-status");
                assert_eq!(
                    status.label(),
                    Some(if accepted {
                        "Saved. You find it under Map."
                    } else {
                        "Not saved."
                    })
                );
                assert!(window.try_find("knowledge-proposal-1").is_none());
                window.remove_window();
            })
            .unwrap();
            let mut refreshed = false;
            while let Ok(command) = commands.try_recv() {
                assert!(!matches!(
                    command,
                    Command::FileIndex(IndexCommand::ReviewKnowledge { .. })
                ));
                refreshed |= matches!(
                    command,
                    Command::FileIndex(IndexCommand::BrowseKnowledge { .. })
                );
            }
            assert_eq!(refreshed, accepted);
        }
    }

    #[test]
    fn what_was_done_is_told_in_plain_words() {
        // The words of the state are matched here, so this fails when they change.
        let notice = |accepted| {
            let mut state = IndexState::default();
            state.apply(&IndexEvent::KnowledgePending(vec![proposal()]));
            state.apply(&IndexEvent::KnowledgeReviewed {
                proposal_id: 1,
                accepted,
            });
            state.knowledge_review_notice.unwrap()
        };
        assert!(matches!(done(&notice(true)), Done::Saved));
        assert!(matches!(done(&notice(false)), Done::Left));
        assert!(matches!(done("The disk is full."), Done::Failed(_)));
        assert!(matches!(done(ANSWERED_ALREADY), Done::Before));
        assert!(matches!(done(SOURCE_CHANGED), Done::Changed));
    }

    /// Regression: with several links, nothing said which file backs which.
    #[test]
    fn each_of_several_links_names_the_files_it_was_read_from() {
        let mut two = proposal();
        let mut other = two.sources[0].clone();
        other.reference.file_id = "other".into();
        other.path = "plans/garden.md".into();
        (other.start_line, other.end_line) = (3, 7);
        two.sources.push(other);
        let mut second = two.draft.relations[0].clone();
        second.object = DraftEndpoint::New("doc".into());
        second.evidence = vec![1, 0];
        two.draft.relations.push(second);
        let read = |proposal: &KnowledgeProposal| {
            facts(&IndexState::default(), proposal)
                .into_iter()
                .filter(|fact| fact.id.starts_with("knowledge-relation-sources"))
                .map(|fact| (fact.label.to_string(), fact.words.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            read(&two),
            [
                (
                    "Where the helper read it: Orchid brief comes from brief.md".to_owned(),
                    "brief.md, line 1".to_owned()
                ),
                (
                    "Where the helper read it: Orchid brief comes from Orchid brief".to_owned(),
                    "garden.md, lines 3 to 7\nbrief.md, line 1".to_owned()
                ),
            ]
        );
        assert!(read(&proposal()).is_empty(), "one link has them all");

        // Two files of one name are told apart by their folders.
        two.sources[0].path = "notes/brief.md".into();
        two.sources[1].path = "plans/2026/brief.md".into();
        assert_eq!(
            read(&two)[1].1,
            "brief.md, lines 3 to 7, in plans › 2026\nbrief.md, line 1, in notes"
        );
        // Two places in one file need no folder.
        two.sources[1].path = "notes/brief.md".into();
        two.sources[1].reference.file_id = two.sources[0].reference.file_id.clone();
        assert_eq!(read(&two)[0].1, "brief.md, line 1");
    }

    /// Regression: "Please give it again" stood under a Yes that could never
    /// work again, because the file had changed.
    #[gpui_kit::test]
    fn a_suggestion_whose_file_changed_can_only_be_refused(cx: &mut TestAppContext) {
        for (width, height, scale) in [(640., 420., 200), (2560., 1440., 100)] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                crate::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Waiting, cx);
                    shell
                });
                Root::new(shell, window, cx)
            });
            let hears = |event: IndexEvent, cx: &mut TestAppContext| {
                events.send_blocking(Event::FileIndex(event)).unwrap();
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                cx.run_until_parked();
            };
            let answers = |id: &'static str, cx: &mut TestAppContext| {
                cx.update_window(window.into(), |_, window, cx| {
                    reveal_review_button(window, id, height, cx);
                    window.click(id, cx);
                })
                .unwrap();
                std::iter::from_fn(|| commands.try_recv().ok())
                    .filter_map(|command| match command {
                        Command::FileIndex(IndexCommand::ReviewKnowledge {
                            proposal_id,
                            approve,
                        }) => Some((proposal_id, approve)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            let mut second = proposal();
            second.id = 2;
            hears(
                IndexEvent::Roots(vec![IndexedRoot {
                    id: "root".into(),
                    path: "/chosen".into(),
                    status: IndexStatus::Ready,
                    progress: IndexProgress::default(),
                    issues: vec![],
                    completed_at: Some(100),
                    auto_refresh: false,
                    scan_options: sovra_core::file_index::ScanOptions::default(),
                    train_ok: false,
                }]),
                cx,
            );
            hears(IndexEvent::KnowledgePending(vec![proposal(), second]), cx);

            // Something else went wrong: the answer can be given again.
            assert_eq!(answers("save-knowledge-1", cx), [(1, true)]);
            hears(
                IndexEvent::KnowledgeNotReviewed {
                    proposal_id: 1,
                    why: "The disk is full.".to_owned().into(),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let status = window.find("knowledge-review-status");
                assert_eq!(status.role(), Some(Role::Alert));
                assert_eq!(
                    status.label(),
                    Some("The disk is full. Your answer was not taken in. Please give it again.")
                );
            })
            .unwrap();

            assert_eq!(answers("save-knowledge-1", cx), [(1, true)]);
            hears(
                IndexEvent::KnowledgeNotReviewed {
                    proposal_id: 1,
                    why: SOURCE_CHANGED.to_owned().into(),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("knowledge-review-status").is_none());
                let said = window.find("knowledge-changed-1");
                assert_eq!(said.role(), Some(Role::Alert));
                assert_eq!(said.label(), Some(SOURCE_CHANGED));
                assert!(said.bounds().right() <= px(width));
                assert!(window.try_find("knowledge-changed-2").is_none());
            })
            .unwrap();
            assert!(answers("save-knowledge-1", cx).is_empty(), "it cannot work");
            assert_eq!(answers("save-knowledge-2", cx), [(2, true)]);
            hears(
                IndexEvent::KnowledgeNotReviewed {
                    proposal_id: 2,
                    why: ANSWERED_ALREADY.to_owned().into(),
                },
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let status = window.find("knowledge-review-status");
                assert_eq!(status.role(), Some(Role::Status), "nothing went wrong");
                assert_eq!(status.label(), Some(ANSWERED_ALREADY));
                assert!(window.try_find("knowledge-proposal-2").is_none());
            })
            .unwrap();
            assert_eq!(answers("reject-knowledge-1", cx), [(1, false)]);
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }

    #[test]
    fn a_long_wording_is_cut_on_the_card_and_whole_in_the_details() {
        let mut long = proposal();
        long.sources[0].text = "garden and orchid ".repeat(60);
        let (shown, whole) = shortened(&long.sources[0].text);
        assert!(
            !whole && shown.ends_with("and…")
                || shown.ends_with("orchid…")
                || shown.ends_with("garden…")
        );
        let source = facts(&IndexState::default(), &long)
            .into_iter()
            .find(|fact| fact.id == "knowledge-proposal-source-note-1-0")
            .unwrap();
        assert!(source.words.contains(long.sources[0].text.trim()));
        let short = facts(&IndexState::default(), &proposal())
            .into_iter()
            .find(|fact| fact.id == "knowledge-proposal-source-note-1-0")
            .unwrap();
        assert!(!short.words.contains("proposes a garden"), "said once");
    }

    #[test]
    fn several_things_in_one_suggestion_are_told_apart() {
        let mut two = proposal();
        let mut second = two.draft.relations[0].clone();
        second.object = DraftEndpoint::New("doc".into());
        two.draft.relations.push(second);
        let labels = facts(&IndexState::default(), &two)
            .into_iter()
            .filter(|fact| fact.id.starts_with("knowledge-relation-meta"))
            .map(|fact| fact.label.to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                "How sure the helper is: Orchid brief comes from brief.md",
                "How sure the helper is: Orchid brief comes from Orchid brief",
            ]
        );
    }

    #[test]
    fn review_dates_are_calendar_dates_and_unknown_is_explicit() {
        assert_eq!(date(Some(0)), "1 Jan 1970, 00:00 UTC");
        assert_eq!(date(None), "Unknown");
        assert_eq!(date(Some(u64::MAX)), "Unknown");
    }
}
