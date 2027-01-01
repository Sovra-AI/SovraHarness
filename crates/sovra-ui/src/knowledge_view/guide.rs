//! How remembering works: a short read, and one made-up example. It opens no store.

use gpui_kit::{AnyElement, FontWeight, Role};
use sovra_core::{GuideKind, GuideTopic};

use super::*;

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let story = memory_explanation();
    v_flex()
        .id("knowledge-guide")
        .test_support()
        .role(Role::Group)
        .aria_label(story.title)
        .w_full()
        .min_w_0()
        .gap(t.space.extra)
        .child(
            div()
                .id("knowledge-intro")
                .test_support()
                .role(Role::Note)
                .aria_label(format!("{} {}", story.title, story.lead))
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(story.lead)),
        )
        .children(
            story
                .topics
                .iter()
                .enumerate()
                .map(|(index, topic)| told(index, *topic, cx)),
        )
        .child(
            v_flex()
                .id("knowledge-search")
                .test_support()
                .role(Role::Note)
                .aria_label(format!("{} {}", story.search.heading, story.search.summary))
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(heading(story.search.heading, cx))
                .child(read(story.search.summary, cx)),
        )
        .child(example(&story, cx))
        .child(finer(&story, shell.knowledge_times_open, cx))
}

fn heading(words: &'static str, cx: &App) -> impl IntoElement + use<> {
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Title, cx)
        .child(words)
}

fn read(words: &'static str, cx: &App) -> impl IntoElement + use<> {
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(design::paragraph(words))
}

/// One thing to know about remembering, with what can be done about it there.
fn told(index: usize, topic: GuideTopic, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let press = match topic.kind {
        GuideKind::Notes => Some(
            design::calm_button("knowledge-guide-add-folder", "Add a folder", cx).on_click(
                cx.listener(|shell, _, window, cx| {
                    shell.open_knowledge(KnowledgePlace::Folders, cx);
                    shell.choose_index_folder(window, cx);
                }),
            ),
        ),
        GuideKind::Kept => None,
        GuideKind::InCharge => Some(
            design::calm_button("knowledge-guide-about-you", "Open About you", cx).on_click(
                cx.listener(|shell, _, _, cx| shell.open_knowledge(KnowledgePlace::AboutYou, cx)),
            ),
        ),
    };
    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(
            v_flex()
                .id(("knowledge-topic", index))
                .test_support()
                .role(Role::Note)
                .aria_label(format!("{}. {}", topic.heading, topic.body))
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(heading(topic.heading, cx))
                .child(read(topic.body, cx)),
        )
        .children(press.map(design::in_sight))
}

/// The made-up example. One tone keeps it apart from what is true of the reader.
fn example(story: &MemoryExplanation, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("knowledge-story")
        .test_support()
        .role(Role::Group)
        .aria_label("A made-up example")
        .w_full()
        .min_w_0()
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.large)
        .gap(t.space.medium)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(heading("A made-up example", cx))
                .child(
                    div()
                        .id("knowledge-example-notice")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(story.example_notice)
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(t.text_secondary)
                        .child(design::paragraph(story.example_notice)),
                ),
        )
        .children(
            story
                .steps
                .iter()
                .enumerate()
                .map(|(index, step)| example_step(index, step, cx)),
        )
        .child(example_ends_with(story.beliefs, cx))
}

fn example_step(index: usize, step: &StoryStep, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let number = index + 1;
    h_flex()
        .id(("knowledge-step", index))
        .test_support()
        .role(Role::Note)
        .aria_label(format!("Step {number}. {} {}", step.heading, step.body))
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(
            div()
                .flex_shrink_0()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(format!("{number}.")),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .w_full()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .font_weight(FontWeight::MEDIUM)
                        .child(step.heading),
                )
                .child(read(step.body, cx)),
        )
}

/// What Sovra has of it in the end: what is true now, and what is history.
fn example_ends_with(beliefs: &[BeliefPicture], cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let sentence = |belief: &BeliefPicture| {
        format!(
            "{}: {} About {}.",
            belief.standing.label(),
            belief.statement,
            belief.about.join(" and ")
        )
    };
    v_flex()
        .id("knowledge-about")
        .test_support()
        .role(Role::Note)
        .aria_label(format!(
            "What Sovra has in the end. {}",
            beliefs.iter().map(sentence).collect::<Vec<_>>().join(" ")
        ))
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .children(beliefs.iter().map(|belief| {
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .when(belief.standing == BeliefStanding::History, |line| {
                    line.text_color(t.text_secondary)
                })
                .child(design::paragraph(sentence(belief)))
        }))
}

/// What few people look for, folded away: the finer points and the exact times.
fn finer(story: &MemoryExplanation, open: bool, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let (words, sign) = if open {
        ("Hide the finer points", IconName::ChevronDown)
    } else {
        (
            "Finer points, and the times Sovra keeps",
            IconName::ChevronRight,
        )
    };
    let fold = v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.medium)
        .child(design::in_sight(
            design::quiet_button("knowledge-times-toggle", Some(sign), words, None, cx)
                .toggled(open)
                .on_click(cx.listener(|shell, _, _, cx| shell.toggle_knowledge_times(cx))),
        ));
    if !open {
        return fold.into_any_element();
    }
    let times: Vec<String> = story
        .times
        .iter()
        .map(|note| format!("{}. {}", note.heading, note.body))
        .collect();
    let label = format!("The times Sovra keeps for a detail. {}", times.join(" "));
    fold.child(
        v_flex()
            .id("knowledge-finer")
            .test_support()
            .role(Role::Note)
            .aria_label(story.finer.join(" "))
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .children(story.finer.iter().map(|point| read(point, cx))),
    )
    .child(
        v_flex()
            .id("knowledge-times")
            .test_support()
            .role(Role::Note)
            .aria_label(label)
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(heading("The times Sovra keeps for a detail", cx))
            .children(story.times.iter().enumerate().map(|(index, note)| {
                v_flex()
                    .id(("knowledge-time", index))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(format!("{}. {}", note.heading, note.body))
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(note.heading),
                    )
                    .child(read(note.body, cx))
            })),
    )
    .into_any_element()
}
