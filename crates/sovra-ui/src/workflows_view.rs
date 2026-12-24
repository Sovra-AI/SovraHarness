//! The Workflows page: where a person's workflows live.
//!
//! This version has the first-use page only: what a workflow is, one everyday
//! example, the way into chat to describe a task, and what the person asked for
//! last. The list of workflows joins the same column, below the start section,
//! so nothing here has to move when it arrives.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::NavTab;

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

/// The built-in skill behind this page. Its shortcut is what the page's buttons
/// start in chat, so the page and `/workflows` go through the same checks.
const SKILL: &str = "workflows";

const WHAT: &str = "A workflow is a task Sovra does the same way every time. You describe it in your own words, the way you would tell a person.";
const EXAMPLE: &str =
    "For example: “When an invoice arrives, read it, ask me if it is over 500, then file it.”";
// Temporary (plan wave 2): remove this line, and `status` which shows it, once a
// workflow can be built and run from here.
const NOT_YET: &str = "Sovra cannot build or run workflows in this version yet. You can describe a task now, and this page shows what you asked for until you sign out or close Sovra.";
const SKILL_OFF: &str = "The “Automate a task” skill is switched off, so there is nothing to start here. Turn it on in Skills to describe a task.";

/// What the Workflows page keeps between frames.
#[derive(Default)]
pub(crate) struct WorkflowsPage {
    /// The words that came with `/workflows`, shown back so none are lost. They
    /// are kept until the person signs out or Sovra closes; nothing saves a
    /// workflow yet.
    asked: Option<String>,
}

impl WorkflowsPage {
    /// What the person asked for last.
    pub(crate) fn asked(&self) -> Option<&str> {
        self.asked.as_deref()
    }

    /// Signing out: what one person asked for is not shown to the next.
    pub(crate) fn forget(&mut self) {
        self.asked = None;
    }
}

impl Shell {
    /// Opens Workflows. Words that came with the shortcut are kept on the page;
    /// opening it with none leaves what was asked before.
    pub(crate) fn open_workflows(&mut self, asked: &str, cx: &mut Context<Self>) {
        let asked = asked.trim();
        if !asked.is_empty() {
            self.workflows.asked = Some(asked.to_owned());
        }
        self.select_tab(NavTab::Workflows, cx);
    }
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    // A skill switched off on the Skills page cannot be started from here either.
    let skill_on = shell.skills.find(SKILL).is_some_and(|skill| skill.enabled);
    let column = v_flex()
        .id("workflows-column")
        .test_support()
        .w_full()
        .min_w_0()
        .max_w(t.layout.reading_width)
        .mx_auto()
        .gap(t.space.large)
        .child(intro(cx))
        .child(note("workflows-example", EXAMPLE, Surface::Subtle, cx))
        .children(
            shell
                .workflows
                .asked()
                .map(|asked| asked_for(asked, skill_on, cx)),
        )
        .child(start(skill_on, cx));
    // The list of workflows goes here, as the column's next child.
    v_flex()
        .id("sovra-workflows-view")
        // A phone reaches what is below the window's edge by scrolling this.
        .role(Role::ScrollView)
        .aria_label("Workflows")
        .test_support()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .p(t.space.large)
        .child(column)
}

/// The page's title and what a workflow is. It has the look of
/// `design::page_header`, with each part named so a paired phone and a test can
/// read it, which the shared header's parts are not.
fn intro(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut intro = v_flex()
        .id("workflows-intro")
        .test_support()
        .w_full()
        .min_w_0()
        .max_w_full()
        .gap(t.space.small);
    if design::is_rtl(cx) {
        intro = intro.text_right();
    }
    intro
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::PageTitle, cx)
                .child(
                    design::paragraph("Workflows")
                        .id("workflows-title")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label("Workflows"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(
                    design::paragraph(WHAT)
                        .id("workflows-what")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(WHAT),
                ),
        )
}

/// A paragraph a screen reader and a paired phone can read by its own name.
fn note(
    id: &'static str,
    text: &'static str,
    surface: Surface,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    div()
        .w_full()
        .min_w_0()
        .p(t.space.medium)
        .sovra_surface(surface, cx)
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .child(
            design::paragraph(text)
                .id(id)
                .test_support()
                .role(Role::Note)
                .aria_label(text),
        )
}

/// What came with `/workflows`, in the person's own words, with the way back to
/// chat to change it.
fn asked_for(asked: &str, skill_on: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let words = asked.to_owned();
    let again = words.clone();
    v_flex()
        .id("workflows-asked")
        .test_support()
        .role(Role::Group)
        .aria_label("You asked for")
        .w_full()
        .min_w_0()
        .p(t.space.medium)
        .gap(t.space.small)
        .sovra_surface(Surface::Matte, cx)
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(
                    design::paragraph("You asked for")
                        .id("workflows-asked-title")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label("You asked for"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Reading, cx)
                .child(
                    design::paragraph(words.clone())
                        .id("workflows-asked-text")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(words),
                ),
        )
        .children(skill_on.then(|| {
            h_flex().w_full().min_w_0().flex_wrap().child(
                design::button("workflows-asked-change", "Change it in chat", cx)
                    .accessibility_label("Change what you asked for in chat")
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.stage_skill(SKILL, &again, window, cx);
                    })),
            )
        }))
}

/// The one way to begin, and what this version can and cannot do with it.
fn start(skill_on: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let action = if skill_on {
        // The same path as Try in chat on the Skills page: Chat opens with the
        // shortcut in the message box and the keyboard there.
        design::primary_button("workflows-describe", "Describe a task in chat", cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.stage_skill(SKILL, "", window, cx)))
    } else {
        // A button that started nothing would look like it worked.
        design::primary_button("workflows-open-skills", "Open Skills", cx)
            .accessibility_label("Open Skills to turn on Automate a task")
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.navigate_to_tab(NavTab::Skills, window, cx);
            }))
    };
    v_flex()
        .id("workflows-start")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(h_flex().w_full().min_w_0().flex_wrap().child(action))
        .children((!skill_on).then(|| words("workflows-skill-off", SKILL_OFF, cx)))
        .child(status(cx))
}

// Temporary (plan wave 2): says that building and running are not here yet.
// Remove this function, its call in `start` and `NOT_YET` together.
fn status(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    words("workflows-status", NOT_YET, cx)
}

/// A quieter line under the action, still read out by its own name.
fn words(
    id: &'static str,
    text: &'static str,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .text_color(t.text_secondary)
        .child(
            design::paragraph(text)
                .id(id)
                .test_support()
                .role(Role::Note)
                .aria_label(text),
        )
}

#[cfg(test)]
mod tests {
    use crate::Shell;
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, TestAppContext, px, size};
    use sovra_core::NavTab;
    use sovra_runtime::Client;

    #[gpui_kit::test]
    fn what_was_asked_is_kept_across_pages_and_forgotten_on_sign_out(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut view = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            view = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = view.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_workflows("  file my invoices \n", cx);
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Workflows);
            assert_eq!(shell.read(cx).workflows.asked(), Some("file my invoices"));
            assert!(window.find("workflows-asked").visible());

            // Another page and back, and opening it again with no words: still there.
            shell.update(cx, |shell, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.open_workflows("   ", cx);
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).workflows.asked(), Some("file my invoices"));

            // New words take the place of the old ones.
            shell.update(cx, |shell, cx| shell.open_workflows("water the plants", cx));
            assert_eq!(shell.read(cx).workflows.asked(), Some("water the plants"));

            shell.update(cx, Shell::logout);
            assert_eq!(shell.read(cx).workflows.asked(), None);
        })
        .unwrap();
    }
}
