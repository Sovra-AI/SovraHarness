//! How remembering works, told with a made-up example. It opens no store.

use super::*;

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let story = memory_explanation();
    v_flex()
        .id("knowledge-guide")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .child(render_intro(&story, cx))
        .child(render_story(&story, cx))
        .child(render_about(&story, cx))
        .child(render_search(&story, cx))
        .child(render_times_toggle(shell.knowledge_times_open, cx))
        .when(shell.knowledge_times_open, |guide| {
            guide.child(render_times(&story, cx))
        })
}

fn render_intro(story: &MemoryExplanation, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let example_notice = "Example only — these people and details are not your saved memories. Open About you to see what Sovra has actually saved.";
    v_flex()
        .id("knowledge-intro")
        .test_support()
        .aria_label(format!("{} {}", story.title, story.lead))
        .child(design::page_header(
            "Knowledge",
            "How Sovra remembers, learns, and keeps context.",
            cx,
        ))
        .child(
            div()
                .mt(t.space.medium)
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(story.lead),
        )
        .child(
            div()
                .id("knowledge-example-notice")
                .test_support()
                .aria_label(example_notice)
                .mt(t.space.small)
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .child(example_notice),
        )
}

fn render_story(story: &MemoryExplanation, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("knowledge-story")
        .test_support()
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.large)
        .gap(t.space.large)
        .children(
            story
                .steps
                .iter()
                .enumerate()
                .map(|(index, step)| render_step(index, step, cx)),
        )
}

fn render_step(
    index: usize,
    step: &StoryStep,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let number = index + 1;
    h_flex()
        .id(("knowledge-step", index))
        .test_support()
        .aria_label(format!("Step {number}. {} {}", step.heading, step.body))
        .w_full()
        .items_start()
        .gap(t.space.medium)
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(t.layout.logo_small)
                .flex_shrink_0()
                .rounded(t.radius.pill)
                .bg(t.nav_active_background)
                .sovra_text(TextRole::Caption, cx)
                .text_color(cx.theme().link)
                .child(number.to_string()),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(step.heading),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .text_color(t.text_secondary)
                        .child(step.body),
                ),
        )
}

fn render_about(story: &MemoryExplanation, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut label = String::from("Who or what this is about. ");
    for belief in story.beliefs {
        label.push_str(&belief_sentence(belief));
        label.push(' ');
    }
    v_flex()
        .id("knowledge-about")
        .test_support()
        .aria_label(label)
        .w_full()
        .sovra_surface(Surface::Subtle, cx)
        .p(t.space.medium)
        .gap(t.space.small)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("Who or what this is about"),
        )
        .children(story.beliefs.iter().map(|belief| render_belief(belief, cx)))
}

fn render_belief(belief: &BeliefPicture, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let surface = match belief.standing {
        BeliefStanding::Current => Surface::Matte,
        BeliefStanding::History => Surface::Subtle,
    };
    v_flex()
        .w_full()
        .sovra_surface(surface, cx)
        .p(t.space.small)
        .gap(t.space.compact)
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(cx.theme().link)
                .child(belief.standing.label()),
        )
        .child(div().sovra_text(TextRole::Body, cx).child(belief.statement))
        .child(
            div()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(format!("About {}", belief.about.join(" and "))),
        )
}

fn belief_sentence(belief: &BeliefPicture) -> String {
    format!(
        "{} {} About {}.",
        belief.standing.label(),
        belief.statement,
        belief.about.join(" and ")
    )
}

fn render_search(story: &MemoryExplanation, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("knowledge-search")
        .test_support()
        .aria_label(format!("{} {}", story.search.heading, story.search.summary))
        .w_full()
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.medium)
        .gap(t.space.compact)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(story.search.heading),
        )
        .child(
            div()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(story.search.summary),
        )
}

fn render_times_toggle(times_open: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let label = if times_open {
        "Hide the times Sovra keeps"
    } else {
        "Show the times Sovra keeps"
    };
    design::button("knowledge-times-toggle", label, cx)
        .ghost()
        .on_click(cx.listener(|shell, _, _, cx| shell.toggle_knowledge_times(cx)))
}

fn render_times(story: &MemoryExplanation, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut label = String::from("The times Sovra keeps. ");
    for note in story.times {
        label.push_str(note.heading);
        label.push_str(". ");
        label.push_str(note.body);
        label.push(' ');
    }
    v_flex()
        .id("knowledge-times")
        .test_support()
        .aria_label(label)
        .w_full()
        .sovra_surface(Surface::Subtle, cx)
        .p(t.space.medium)
        .gap(t.space.small)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("The times Sovra keeps"),
        )
        .children(story.times.iter().enumerate().map(|(index, note)| {
            v_flex()
                .id(("knowledge-time", index))
                .test_support()
                .aria_label(format!("{} {}", note.heading, note.body))
                .gap(t.space.compact)
                .child(div().sovra_text(TextRole::Body, cx).child(note.heading))
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .text_color(t.text_secondary)
                        .child(note.body),
                )
        }))
}
