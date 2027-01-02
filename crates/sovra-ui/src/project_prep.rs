//! Chat keeps ownership of a multi-step request until its project brief is ready.
use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole},
    shell::Shell,
};
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div,
};
use sovra_core::{
    Command, NavTab,
    code_preparation::Preparation,
    project_prep::{Action, Journey, Request, Response, Step},
};

#[derive(Default)]
pub(crate) struct PreparationView {
    active: Option<Journey>,
    /// Whether the person typed the request of `active`.
    typed: bool,
    serial: u64,
    picker: Option<Task<()>>,
}

impl Shell {
    pub(crate) fn prepare_project(
        &mut self,
        prompt: String,
        plan: Preparation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.is_generating {
            return;
        }
        self.cancel_preparation(cx);
        self.preparation.typed = self.state.person_types();
        let earlier = self.earlier_for_code_entry();
        self.state.record_project_request(&prompt);
        self.preparation.active = Some(Journey::new(
            self.state.session_id.clone(),
            prompt,
            earlier,
            plan,
        ));
        self.clear_composer(window, cx);
        self.chat.follow_latest();
        self.persist_active_thread(cx);
        self.continue_preparation(cx);
        self.refresh(cx);
    }

    fn continue_preparation(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.preparation.active.as_mut() else {
            return;
        };
        self.preparation.serial = self.preparation.serial.wrapping_add(1);
        let request = job.request(self.preparation.serial);
        if let Err(error) = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::PrepareProject(request))
        {
            job.step = Step::Failed(error.to_string());
        }
        cx.notify();
    }

    pub(crate) fn cancel_preparation(&mut self, cx: &mut Context<Self>) {
        if self.preparation.active.take().is_some() {
            self.preparation.picker = None;
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::PrepareProject(Request {
                    id: self.preparation.serial,
                    action: Action::Cancel,
                }));
            cx.notify();
        }
    }

    pub(crate) fn project_prepared(&mut self, response: &Response, cx: &mut Context<Self>) {
        if self.preparation.serial != response.id {
            return;
        }
        let Some(job) = self.preparation.active.as_mut() else {
            return;
        };
        if job.chat != self.state.session_id {
            self.cancel_preparation(cx);
            return;
        }
        if job.accept(response) {
            self.continue_preparation(cx);
        } else if matches!(job.step, Step::Ready { .. })
            && self.state.showing_chat()
            && self.composer_input.read(cx).value().is_empty()
            && !self.state.is_generating
            && !self.code_view.read(cx).has_agent_draft(cx)
        {
            self.review_project(cx);
        }
        cx.notify();
    }

    fn review_project(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.preparation.active.as_ref() else {
            return;
        };
        let Some((folder, brief)) = job.review() else {
            return;
        };
        if job.chat != self.state.session_id
            || self.state.is_generating
            || self.code_view.read(cx).has_agent_draft(cx)
        {
            return;
        }
        let Step::Ready { notes, .. } = &job.step else {
            return;
        };
        let mut reply = format!(
            "Ready for review in Code. Nothing has started yet.\n\nProposed folder\n`{folder}`"
        );
        if !notes.is_empty() {
            reply.push_str("\n\n");
            reply.push_str(notes);
        }
        self.state.record_project_result(&reply);
        self.persist_active_thread(cx);
        self.preparation.active = None;
        self.code_view
            .update(cx, |view, cx| view.review_chat_project(folder, brief, cx));
        self.select_tab(NavTab::Code, cx);
    }

    fn pick_parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) || self.preparation.picker.is_some() {
            return;
        }
        let serial = self.preparation.serial;
        let result = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose a parent folder".into()),
        });
        self.preparation.picker = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = result.await;
            let _ = this.update_in(cx, |shell, _, cx| {
                shell.preparation.picker = None;
                if shell.preparation.serial != serial {
                    return;
                }
                if let Some(job) = shell.preparation.active.as_mut() {
                    match answer {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.first().and_then(|p| p.to_str()) {
                                job.parent = Some(path.to_owned());
                                shell.continue_preparation(cx);
                            }
                        }
                        Ok(Ok(None)) => {}
                        _ => {
                            job.step =
                                Step::Failed("Couldn’t open the folder picker. Try again.".into());
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> Option<gpui_kit::AnyElement> {
    let job = shell
        .preparation
        .active
        .as_ref()
        .filter(|job| job.chat == shell.state.session_id)?;
    let t = design::tokens(cx);
    let picking = shell.preparation.picker.is_some();
    let draft = shell.code_view.read(cx).has_agent_draft(cx);
    let (title, detail) = match &job.step {
        Step::Looking => (
            "Finding your folder…",
            job.plan.folder.clone().unwrap_or_default(),
        ),
        Step::Preparing => {
            if let Some(query) = &job.plan.query {
                (
                    "Searching the web…",
                    job.parent.as_ref().map_or_else(
                        || query.clone(),
                        |folder| format!("Found {folder} · {query}"),
                    ),
                )
            } else {
                (
                    "Checking the project location…",
                    job.parent.clone().unwrap_or_default(),
                )
            }
        }
        Step::Choose(choices) if choices.is_empty() => (
            "Choose the parent folder",
            format!(
                "I couldn’t find “{}” in the folders I checked. Nothing has started.",
                job.plan.folder.as_deref().unwrap_or_default()
            ),
        ),
        Step::Choose(_) => (
            "Which folder did you mean?",
            "Choose where to put the new project.".into(),
        ),
        Step::Failed(message) => ("Project preparation paused", message.clone()),
        Step::Ready { .. } if draft => (
            "Your project is ready",
            "Finish or clear your draft in Code → New session, then review this project."
                .to_owned(),
        ),
        Step::Ready { folder, .. } => ("Ready to review", folder.clone()),
    };
    let mut card = v_flex()
        .id("chat-project-preparation")
        .test_support()
        .role(Role::Status)
        .aria_label(format!("{title} {detail}"))
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .max_h(if shell.short_window {
            t.layout.composer_menu_compact_max_height
        } else {
            t.layout.composer_menu_max_height
        })
        .min_h_0()
        .overflow_y_scroll()
        .sovra_surface(Surface::Elevated, cx)
        .child(div().sovra_text(TextRole::SectionTitle, cx).child(title))
        .child(
            div()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(detail),
        );
    if let Step::Choose(choices) = &job.step {
        for (i, path) in choices.iter().enumerate() {
            let path = path.clone();
            card = card.child(
                design::button(format!("chat-project-folder-{i}"), path.clone(), cx)
                    .accessibility_label(format!("Use folder {path}"))
                    .tooltip(path.clone())
                    .disabled(picking)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(job) = shell.preparation.active.as_mut() {
                            job.parent = Some(path.clone());
                            shell.continue_preparation(cx);
                        }
                    })),
            );
        }
    }
    let mut actions = h_flex().w_full().flex_wrap().gap(t.space.small);
    if matches!(job.step, Step::Ready { .. }) {
        actions = actions.child(
            design::primary_button("chat-project-review", "Review in Code", cx)
                .disabled(draft || shell.state.is_generating)
                .on_click(cx.listener(|shell, _, _, cx| shell.review_project(cx))),
        );
    }
    if matches!(job.step, Step::Failed(_) | Step::Choose(_)) {
        actions = actions
            .child(
                design::primary_button("chat-project-browse", "Choose folder…", cx)
                    .disabled(picking)
                    .on_click(cx.listener(|shell, _, window, cx| shell.pick_parent(window, cx))),
            )
            .child(
                design::button("chat-project-retry", "Try again", cx)
                    .disabled(picking)
                    .on_click(cx.listener(|shell, _, _, cx| shell.continue_preparation(cx))),
            );
    }
    Some(
        card.child(
            actions.child(
                design::button("chat-project-cancel", "Cancel", cx)
                    .accessibility_label("Cancel project preparation")
                    .on_click(cx.listener(|shell, _, window, cx| {
                        let text = shell.preparation.active.as_ref().map(|j| j.prompt.clone());
                        shell.cancel_preparation(cx);
                        if shell.composer_input.read(cx).value().is_empty()
                            && let Some(text) = text
                        {
                            shell.fill_composer_draft(&text, window, cx);
                            if !shell.preparation.typed {
                                shell.put_not_typed(vec![text]);
                            }
                        }
                    })),
            ),
        )
        .into_any_element(),
    )
}
