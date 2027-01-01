//! What Sovra knows about a person, and the switch that stops it learning more.

use super::*;

/// The saved record a chat pointed to, with the way back to that chat.
pub(super) fn source_from_chat(
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("sovra-memory-source-view")
        .role(gpui_kit::Role::ScrollView)
        .aria_label("Memory source")
        .test_support()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .items_center()
        .overflow_y_scroll()
        .p(t.space.medium)
        .child(
            v_flex()
                .id("knowledge-column")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .max_w(t.layout.reading_width)
                .mx_auto()
                .gap(t.space.small)
                .child(
                    h_flex().child(
                        design::text_button("memory-back-chat", "Back to conversation", cx)
                            .icon(IconName::ChevronLeft)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.select_tab(sovra_core::NavTab::Chat, cx);
                            })),
                    ),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(t.text_secondary)
                        .child("The saved record behind this reference. A reference alone does not prove the reply is correct."),
                )
                .child(shell.memory_view.clone()),
        )
}

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let reading = shell.memory_view.read(cx).reading_source();
    v_flex()
        .id("knowledge-about-you")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .when(!reading, |page| page.child(render_memory_status(shell, cx)))
        .child(shell.memory_view.clone())
}

fn render_memory_status(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex().id("conversation-memory-status").test_support()
                .aria_label(format!("Conversation memory. {} Messages may be sent to your selected AI service. Saved details are stored on this computer.", shell.workspace().memory_status.label()))
                .w_full().min_w_0().sovra_surface(Surface::Matte, cx)
                .p(t.space.medium).gap(t.space.small)
                .child(design::page_header("What I know about you", "Your helpers keep these in mind in every chat: your preferences, important people, work and plans, with sources you can check.", cx))
                .child(div().id("memory-working-status").role(gpui_kit::Role::Status)
                    .aria_label(shell.workspace().memory_status.label().to_owned())
                    .sovra_text(TextRole::Body, cx).child(shell.workspace().memory_status.label().to_owned()))
                .child(div().sovra_text(TextRole::Caption, cx).child("Sovra learns useful details from what you share in chat using your selected AI service. Saved details stay on this computer. Pause below to stop automatic learning and recall; your saved history stays."))
                .child(Checkbox::new("knowledge-memory-toggle")
                    .cursor_pointer()
                    .disabled(!shell.models().read(cx).state.loaded)
                    .label("Remember across conversations")
                    .checked(shell.models().read(cx).state.preferences.agent_settings.memory_enabled)
                    .on_click(cx.listener(|shell, checked, _, cx| {
                        shell.models().update(cx, |models, cx| {
                            let mut settings = models.state.preferences.agent_settings.clone();
                            settings.memory_enabled = *checked;
                            models.save_agent_settings(settings, cx);
                        });
                        cx.notify();
                    })))
                .child(crate::widgets::train_mark::checkbox(
                    "knowledge-personal-train-ok",
                    shell.models().read(cx).state.preferences.agent_settings.personal_train_ok,
                )
                    .disabled(!shell.models().read(cx).state.loaded)
                    .on_click(cx.listener(|shell, checked, _, cx| {
                        shell.models().update(cx, |models, cx| {
                            let mut settings = models.state.preferences.agent_settings.clone();
                            settings.personal_train_ok = *checked;
                            models.save_agent_settings(settings, cx);
                        });
                        cx.notify();
                    })))
                .child(div().sovra_text(TextRole::Caption, cx).child("Lets Training learn from your saved details. Nothing here is used for training until you switch this on."))
}
