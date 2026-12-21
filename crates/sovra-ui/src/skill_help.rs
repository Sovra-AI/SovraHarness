//! In-chat help is transient. It never becomes a saved turn or model context.
use gpui_kit::component::{Sizable as _, button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::{
    Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::{NavTab, group::GroupPage, skills::Skill};

use crate::{
    design::{self, SovraStyled as _, Surface, TextRole},
    shell::Shell,
};

impl Shell {
    pub(crate) fn show_skill_help(&mut self, name: String, cx: &mut Context<Self>) {
        self.select_tab(NavTab::Chat, cx);
        self.skill_menu.help = Some(name);
        cx.notify();
    }

    fn use_example(&mut self, mut draft: String, window: &mut Window, cx: &mut Context<Self>) {
        // A separator commits a bare shortcut so Enter runs it on the next press.
        if !draft.contains(char::is_whitespace) {
            draft.push(' ');
        }
        self.fill_composer_draft(&draft, window, cx);
        self.composer_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }
}

pub(crate) fn render(
    shell: &Shell,
    skill: &Skill,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let groups = skill.name == "groups";
    let title = skill.friendly_card_copy().friendly_title;
    let replacing = !shell.composer_input.read(cx).value().is_empty();
    let panel = v_flex()
        .id("chat-skill-help")
        .role(Role::Group)
        .aria_label(format!("Help with {title}"))
        .test_support()
        .w_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .items_center()
        .py(t.space.small);
    let mut content = v_flex()
        .w_full()
        .max_w(t.chat.column_width)
        .min_w_0()
        .flex_shrink_0()
        .gap(t.space.medium)
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(title),
                )
                .child(
                    design::button("close-skill-help", "Close", cx)
                        .ghost()
                        .accessibility_label("Close skill help")
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.skill_menu.help = None;
                            shell
                                .composer_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                            cx.notify();
                        })),
                ),
        );
    if groups && skill.enabled {
        let summary = shell.groups(cx).chat_summary();
        content = content.child(
            v_flex()
                .w_full()
                .gap(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .p(t.space.medium)
                .child(
                    div()
                        .id("chat-group-names")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(summary.clone())
                        .sovra_text(TextRole::Body, cx)
                        .child(summary),
                )
                .child(
                    design::primary_button("help-open-groups", "Open Groups", cx)
                        .accessibility_label("Open Sovra Groups")
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.skill_menu.help = None;
                            shell.select_tab(NavTab::Groups, cx);
                        })),
                ),
        );
    }
    content = content.child(div().sovra_text(TextRole::Body, cx).child(skill.help()));
    if !skill.enabled {
        return panel.child(
            content.child(div().child("This skill is off. Turn it on in Skills to use it.")),
        );
    }
    let hint = if replacing {
        "Choosing an example replaces the words below. You can undo the change."
    } else {
        "Choose an example to fill the box. Edit it before you press Enter."
    };
    content = content.child(
        div()
            .sovra_text(TextRole::Caption, cx)
            .text_color(t.text_secondary)
            .child(hint),
    );
    for (index, draft) in skill.examples().into_iter().enumerate() {
        let Ok(Some(invocation)) = shell.skills.resolve(&draft) else {
            continue;
        };
        let label = if let Some(page) = draft
            .strip_prefix("/groups ")
            .and_then(|id| GroupPage::ALL.into_iter().find(|p| p.id() == id))
        {
            format!("{} · {}", page.title(), page.what())
        } else if invocation.arguments.is_empty() {
            invocation.skill.friendly_card_copy().friendly_title
        } else if invocation.skill.name == skill.name {
            invocation.arguments.to_owned()
        } else {
            format!("{} · {}", invocation.skill.title, invocation.arguments)
        };
        let action = if replacing {
            "Replace draft"
        } else {
            "Use example"
        };
        content = content.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .sovra_surface(Surface::Glass, cx)
                .p(t.space.small)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .sovra_text(TextRole::Body, cx)
                        .child(label.clone()),
                )
                .child(
                    design::button(("skill-help-example", index), action, cx)
                        .small()
                        .accessibility_label(format!("{action} — {label}"))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.use_example(draft.clone(), window, cx);
                        })),
                ),
        );
    }
    panel.child(content)
}
