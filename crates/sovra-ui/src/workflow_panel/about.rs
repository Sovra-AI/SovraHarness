//! The mark at the message box that says which workflow a message is about.
//!
//! With a workflow open beside the chat, "also list my letters" can be meant for it or
//! for the helper itself. The person sees which it is and can change it, so nothing is
//! guessed from their words: with the mark on, the helper gets that workflow and what
//! changes it, and nothing else.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::workflows::{WorkflowId, in_quotes};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

impl Shell {
    /// The workflow the pane shows beside the open chat, when what is written there can
    /// be about it.
    fn workflow_here(&self, cx: &App) -> Option<(String, WorkflowId)> {
        let pane = self.workflow_pane.read(cx);
        let shown = pane.wanted()?.clone();
        let here = pane.beside() == self.state.session_id;
        (here && self.state.can_be_about_a_workflow()).then(|| (pane.beside().to_owned(), shown))
    }

    /// The workflow the next message is about, and its chat: the one beside it, unless
    /// the person took the mark off. It goes along with what they write.
    pub(crate) fn workflow_beside(&self, cx: &App) -> Option<(String, WorkflowId)> {
        self.workflow_here(cx)
            .filter(|here| self.not_about.as_ref() != Some(here))
    }

    /// Puts the mark on or takes it off, for as long as this workflow stays open.
    fn write_about_it(&mut self, on: bool, cx: &mut Context<Self>) {
        self.not_about = self.workflow_here(cx).filter(|_| !on);
        cx.notify();
    }
}

/// Over the message box, while a workflow is open beside the chat. `for_a_skill` is
/// whether the draft begins with a skill, which says itself what it is for.
pub(crate) fn about_strip(
    shell: &Shell,
    for_a_skill: bool,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let here = shell.workflow_here(cx).filter(|_| !for_a_skill)?;
    let t = design::tokens(cx);
    let name = shell.state.workflow_desk.row(&here.1).map_or_else(
        || "this workflow".to_owned(),
        |row| in_quotes(&row.shown_as),
    );
    if shell.not_about.as_ref() == Some(&here) {
        return Some(
            design::button("chat-about-workflow-on", format!("Write about {name}"), cx)
                .ghost()
                .xsmall()
                .icon(IconName::Workflow)
                .min_h(t.layout.compact_control_height)
                .max_w_full()
                .tooltip("Your messages are then about this workflow, and change only it")
                .on_click(cx.listener(|shell, _, _, cx| shell.write_about_it(true, cx)))
                .into_any_element(),
        );
    }
    let mark = h_flex()
        .id("chat-about-workflow")
        .test_support()
        .aria_label(format!("Your message is about the workflow {name}"))
        .max_w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.compact)
        .pl(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(
            Icon::new(IconName::Workflow)
                .xsmall()
                .flex_shrink_0()
                .text_color(cx.theme().link),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Caption, cx)
                .child(format!("About {name}")),
        )
        .child(
            design::button("chat-about-workflow-off", "", cx)
                .ghost()
                .xsmall()
                .icon(IconName::Close)
                .flex_shrink_0()
                .min_h(t.layout.compact_control_height)
                .accessibility_label(format!("Write about something other than {name}"))
                .tooltip("Take this off to ask about anything else")
                .on_click(cx.listener(|shell, _, _, cx| shell.write_about_it(false, cx))),
        );
    Some(h_flex().w_full().min_w_0().child(mark).into_any_element())
}
