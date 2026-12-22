//! The branch list leads to one review, with one explicit action. Keep drafts
//! separate from Git reports so refreshing, switching projects and retries are safe.
use super::*;
use sovra_core::code::integration::{MAX_INSTRUCTIONS, Phase, Report, Request};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Flow {
    serial: u64,
    current: Option<Arc<Report>>,
    drafts: BTreeMap<(String, String), Draft>,
    acknowledged: Option<String>,
    show_files: bool,
}

struct Draft {
    input: Entity<TextareaState>,
    _changes: Subscription,
}

impl Flow {
    fn id(&mut self) -> String {
        self.serial = self.serial.wrapping_add(1);
        format!("desktop-{}", self.serial)
    }
    fn input(&self, report: &Report) -> Option<&Entity<TextareaState>> {
        self.drafts
            .get(&(report.project.clone(), report.source.clone()))
            .map(|draft| &draft.input)
    }
}

impl CodeView {
    pub(super) fn begin_git_review(
        &mut self,
        source: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.git_map.project.clone() else {
            return;
        };
        let flow = &mut self.git_map.review;
        if let Some(name) = source {
            flow.drafts
                .entry((project.clone(), name.to_owned()))
                .or_insert_with(|| {
                    let input = cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .placeholder("For example, run the tests and check the sign-in screen.")
                            .auto_grow(2, 5)
                    });
                    let changes = cx.subscribe(&input, |view, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            view.git_map.review.acknowledged = None;
                            cx.notify();
                        }
                    });
                    Draft {
                        input,
                        _changes: changes,
                    }
                });
        }
        let request = Request::read(&project, flow.id(), source);
        self.send_integration(request, cx);
    }

    fn send_integration(&mut self, request: Request, cx: &mut Context<Self>) {
        let mut report = Report::start(&request);
        if let Err(e) = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Code(CodeCommand::Integrate(Box::new(request))))
        {
            report.finish(Phase::Blocked, e.to_string());
        }
        let flow = &mut self.git_map.review;
        flow.acknowledged = None;
        flow.show_files = false;
        flow.current = Some(Arc::new(report));
        cx.notify();
    }

    pub(in crate::code_view) fn observe_integration(
        &mut self,
        report: &Arc<Report>,
        cx: &mut Context<Self>,
    ) {
        let flow = &mut self.git_map.review;
        if flow
            .current
            .as_ref()
            .is_some_and(|old| old.request == report.request && old.project == report.project)
        {
            if report.phase == Phase::Done && report.commits > 0 {
                flow.drafts
                    .remove(&(report.project.clone(), report.source.clone()));
            }
            flow.current = Some(report.clone());
        }
        if matches!(report.phase, Phase::Done | Phase::Blocked)
            && self.git_map.project.as_ref() == Some(&report.project)
        {
            // Shell is applying this event. Read it again on the next render.
            self.git_map.project = None;
        }
        cx.notify();
    }

    fn approve_integration(&mut self, cx: &mut Context<Self>) {
        let flow = &mut self.git_map.review;
        let Some(report) = flow.current.clone().filter(|r| {
            r.phase == Phase::Ready && Some(&r.project) == self.git_map.project.as_ref()
        }) else {
            return;
        };
        let instructions = flow.input(&report).map_or_else(String::new, |input| {
            input.read(cx).value().trim().to_owned()
        });
        if !instructions.is_empty() && flow.acknowledged.as_ref() != Some(&instructions) {
            return;
        }
        let request = report.confirmed(flow.id(), instructions);
        if request.reviewed(Some(&report)) {
            self.send_integration(request, cx);
        }
    }

    pub(super) fn git_review(&self, project: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let flow = &self.git_map.review;
        let report = flow.current.as_ref().filter(|r| r.project == project)?;
        let t = design::tokens(cx);
        let pull = report.source.is_empty();
        let title = match report.phase {
            Phase::Checking => "Checking the project",
            Phase::Ready if pull => "Review remote updates",
            Phase::Ready => "Review merge",
            Phase::Updating => "Pulling updates",
            Phase::Merging => "Merging changes",
            Phase::Done => "Git update complete",
            Phase::Blocked => "Git needs your attention",
        };
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .p(t.space.large)
            .gap(t.space.medium)
            .child(
                div()
                    .id("git-review-title")
                    .role(Role::Heading)
                    .test_support()
                    .aria_label(title)
                    .sovra_text(TextRole::PageTitle, cx)
                    .child(title),
            )
            .child(agents::caption(visible(project).into_owned(), cx));
        let mut card = v_flex()
            .w_full()
            .min_w_0()
            .p(t.space.medium)
            .gap(t.space.small)
            .sovra_surface(Surface::Matte, cx)
            .rounded(t.radius.card);
        let from = if pull {
            &report.upstream
        } else {
            &report.source
        };
        if !from.is_empty() && !report.target.is_empty() {
            let route = format!("{}  →  {}", visible(from), visible(&report.target));
            card = card.child(
                div()
                    .id("git-review-route")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(route.clone())
                    .whitespace_normal()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(route),
            );
        }
        if report.phase != Phase::Ready {
            for line in &report.steps {
                card = card.child(agents::caption(
                    format!("· {}", line.trim_end_matches('…')),
                    cx,
                ));
            }
        }
        let text = if report.phase == Phase::Ready && pull {
            if report.upstream.is_empty() {
                "This branch has no remote branch to pull from. Set its upstream in Git first."
                    .to_owned()
            } else {
                "Download updates and move this branch forward only if the histories fit. If both sides have new commits, Git will stop. Nothing is pushed.".to_owned()
            }
        } else {
            report.message.clone()
        };
        card = card.child(
            div()
                .id("git-review-status")
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(text),
        );
        if report.phase == Phase::Ready && !pull {
            let label = format!(
                "{} · {} → {}",
                counted(
                    usize::try_from(report.commits).unwrap_or(usize::MAX),
                    "commit",
                    "commits"
                ),
                short(&report.tip),
                short(&report.head)
            );
            card = card.child(agents::caption(label, cx))
                .child(agents::caption("Only committed changes are included. The source branch and folder stay in place. Nothing is pushed.", cx));
        }
        if !report.files.is_empty() {
            let label = format!(
                "{} {}",
                if flow.show_files { "Hide" } else { "Show" },
                counted(report.files.len(), "file", "files")
            );
            card = card.child(
                design::button("git-review-files", label, cx)
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| {
                        let flow = &mut view.git_map.review;
                        flow.show_files = !flow.show_files;
                        cx.notify();
                    })),
            );
            if flow.show_files {
                for path in &report.files {
                    card = card.child(agents::caption(visible(path).into_owned(), cx));
                }
            }
        }
        body = body.child(card);
        let mut ready = report.phase == Phase::Ready && (!pull || !report.upstream.is_empty());
        if report.phase == Phase::Ready
            && let Some(input) = flow.input(report)
        {
            let words = input.read(cx).value().trim().to_owned();
            body = body.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Merge instructions (optional)"),
                    )
                    .child(
                        Textarea::new(input)
                            .aria_label("Merge instructions (optional)")
                            .w_full(),
                    ),
            );
            if words.len() > MAX_INSTRUCTIONS {
                ready = false;
                body = body.child(agents::caption(
                    "Shorten the instructions before continuing.",
                    cx,
                ));
            } else if !words.is_empty() {
                let checked = flow.acknowledged.as_ref() == Some(&words);
                ready = checked;
                body = body.child(agents::caption("These are steps for you or a helper to complete before merging. Git won’t run them.", cx));
                body = body.child(self.instruction_actions(report, words, checked, cx));
            }
        }
        let mut actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        if report.phase == Phase::Ready && (!pull || !report.upstream.is_empty()) {
            let label = if pull { "Pull updates" } else { "Merge now" };
            actions = actions.child(
                design::primary_button("git-review-approve", label, cx)
                    .disabled(!ready)
                    .on_click(cx.listener(|view, _, _, cx| view.approve_integration(cx))),
            );
        }
        if report.phase == Phase::Blocked {
            let source = (!pull).then(|| report.source.clone());
            actions = actions.child(
                design::primary_button("git-review-retry", "Check again", cx).on_click(
                    cx.listener(move |view, _, window, cx| {
                        view.begin_git_review(source.as_deref(), window, cx);
                    }),
                ),
            );
        }
        if !matches!(report.phase, Phase::Updating | Phase::Merging) {
            let label = if report.phase == Phase::Ready {
                "Cancel"
            } else {
                "Back to branches"
            };
            actions = actions.child(design::button("git-review-back", label, cx).on_click(
                cx.listener(|view, _, _, cx| {
                    view.git_map.review.current = None;
                    view.git_map.project = None;
                    cx.notify();
                }),
            ));
        }
        Some(body.child(actions).into_any_element())
    }

    fn instruction_actions(
        &self,
        report: &Report,
        words: String,
        checked: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        if let Some(shell) = self.shell.upgrade() {
            for card in shell
                .read(cx)
                .state
                .code
                .board
                .cards()
                .into_iter()
                .filter(|card| {
                    card.project == report.project
                        && card.branch.as_deref() == Some(report.source.as_str())
                        && !matches!(
                            card.state,
                            sovra_core::code::board::AgentState::Working
                                | sovra_core::code::board::AgentState::NeedsYou
                        )
                })
            {
                let id = card.id.clone();
                let task = format!(
                    "Prepare this branch for a merge. Follow these instructions, report the results and stop. Do not merge, switch branches or push.\n\n{words}"
                );
                let label = format!("Ask {} to prepare", card.title);
                actions = actions.child(
                    design::button(
                        format!("git-review-helper-{id}"),
                        card.number.map_or_else(
                            || "Ask helper".to_owned(),
                            |n| format!("Ask helper #{n}"),
                        ),
                        cx,
                    )
                    .accessibility_label(label.clone())
                    .tooltip(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.git_map.review.current = None;
                        view.dispatch(
                            CodeCommand::Send {
                                session_id: id.clone(),
                                prompt: task.clone(),
                            },
                            cx,
                        );
                        view.open_agent(&id, cx);
                    })),
                );
            }
        }
        let label = if checked {
            "✓ Instructions followed"
        } else {
            "I’ve checked these steps"
        };
        actions
            .child(
                design::button("git-review-checked", label, cx)
                    .selected(checked)
                    .toggled(checked)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.git_map.review.acknowledged = (!checked).then(|| words.clone());
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

fn short(id: &str) -> &str {
    &id[..id.floor_char_boundary(8.min(id.len()))]
}
