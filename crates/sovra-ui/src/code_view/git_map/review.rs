//! The branch list leads to one review, with one explicit action. Keep drafts
//! separate from Git reports so refreshing, switching projects and retries are safe.
use super::*;
use design::FitsPane as _;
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
    pub(super) fn updating(&self) -> Option<&Report> {
        self.current
            .as_deref()
            .filter(|r| matches!(r.phase, Phase::Updating | Phase::Merging))
    }

    // There is one review slot. Keep an in-flight change reachable if someone
    // switches projects, and never let a second preview replace its progress.
    pub(super) fn progress_link(&self, cx: &Context<CodeView>) -> Option<AnyElement> {
        let running = self.updating()?;
        let folder = running.project.clone();
        let name = visible(sovra_core::code::board::folder_name(&folder));
        let text = format!("Updating {name} · {}", visible(&running.message));
        let t = design::tokens(cx);
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    div().prefer_width(t.layout.card_min_width).child(
                        agents::caption(text.clone(), cx)
                            .id("code-git-active-update")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(text),
                    ),
                )
                .child(
                    design::button("code-git-show-progress", "View progress", cx)
                        .tooltip(visible(&folder).into_owned())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.choose_project(&folder, window, cx);
                        })),
                )
                .into_any_element(),
        )
    }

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
    /// Leave a preview without approving it or discarding its instructions.
    /// A running Git change has no cancel action, even on the keyboard.
    pub(in crate::code_view) fn git_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let map = &mut self.git_map;
        if let Some(report) = map
            .review
            .current
            .as_ref()
            .filter(|r| Some(&r.project) == map.project.as_ref())
        {
            if matches!(report.phase, Phase::Updating | Phase::Merging) {
                return;
            }
            map.review.current = None;
        } else if map.history {
            if map.commit.take().is_none() {
                map.history = false;
                map.scroll.set_offset(gpui_kit::Point::default());
            }
        } else if !map.search.read(cx).value().is_empty() {
            map.search
                .update(cx, |search, cx| search.set_value("", window, cx));
        } else {
            map.details.clear();
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn begin_git_review(
        &mut self,
        source: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git_map.review.updating().is_some() {
            return;
        }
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

    pub(super) fn git_review(
        &self,
        project: &str,
        repo: Option<&Repository>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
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
            .child(agents::caption(visible(project).into_owned(), cx))
            .children(repo.and_then(|repo| checkout_scope(repo, project, cx)));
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
            let endpoint = |icon, title: &'static str, branch: &str, id: &str| {
                let label = if id.is_empty() {
                    title.to_owned()
                } else {
                    format!("{title} · {}", short(id))
                };
                v_flex()
                    .prefer_width(t.layout.card_min_width)
                    .gap(t.space.hair)
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap(t.space.compact)
                            .child(Icon::new(icon).small().flex_shrink_0())
                            .child(agents::caption(label, cx)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(visible(branch).into_owned()),
                    )
            };
            card = card.child(
                h_flex()
                    .id("git-review-route")
                    .test_support()
                    .role(Role::Group)
                    .aria_label(route)
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .flex_wrap()
                    .gap(t.space.small)
                    .pb(t.space.small)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(endpoint(IconName::GitBranch, "From", from, &report.tip))
                    .child(endpoint(
                        if pull {
                            IconName::ArrowDown
                        } else {
                            IconName::GitMerge
                        },
                        "Into current branch",
                        &report.target,
                        &report.head,
                    )),
            );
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
        let symbol = match report.phase {
            Phase::Updating | Phase::Merging | Phase::Checking => {
                design::spinner(Icon::new(IconName::LoaderCircle).text_color(t.text_secondary))
            }
            Phase::Blocked => Icon::new(IconName::CircleAlert)
                .small()
                .text_color(cx.theme().danger)
                .into_any_element(),
            Phase::Done => Icon::new(IconName::CircleCheck)
                .small()
                .text_color(cx.theme().success)
                .into_any_element(),
            Phase::Ready => Icon::new(if pull {
                IconName::ArrowDown
            } else {
                IconName::GitMerge
            })
            .small()
            .into_any_element(),
        };
        card = card.child(
            h_flex()
                .id("git-review-status")
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(symbol)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(text),
                ),
        );
        if report.phase != Phase::Ready {
            for line in &report.steps {
                card = card.child(agents::caption(
                    format!("· {}", line.trim_end_matches('…')),
                    cx,
                ));
            }
        }
        if report.phase == Phase::Ready && !pull {
            let n = counted(
                usize::try_from(report.commits).unwrap_or(usize::MAX),
                "commit",
                "commits",
            );
            card = card.child(agents::caption(format!(
                "{n} to merge. Uncommitted files stay in the original folder. The source branch stays in place. Nothing is pushed."
            ), cx));
            for (i, commit) in report.commit_preview.iter().enumerate() {
                card = card.child(note(
                    format!("git-review-commit-{i}"),
                    format!("{} · {}", short(&commit.id), visible(&commit.subject)),
                    cx,
                ));
            }
            let more = report
                .commits
                .saturating_sub(report.commit_preview.len() as u64);
            if more > 0 && !report.commit_preview.is_empty() {
                card = card.child(agents::caption(format!("+ {more} earlier"), cx));
            }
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
                    .toggled(flow.show_files)
                    .selected(flow.show_files)
                    .on_click(cx.listener(|view, _, _, cx| {
                        let flow = &mut view.git_map.review;
                        flow.show_files = !flow.show_files;
                        cx.notify();
                    })),
            );
            if flow.show_files {
                for (i, path) in report.files.iter().enumerate() {
                    let label = visible(path).into_owned();
                    card = card.child(
                        agents::caption(label.clone(), cx)
                            .id(gpui_kit::SharedString::from(format!("git-review-file-{i}")))
                            .test_support()
                            .role(Role::Note)
                            .aria_label(label),
                    );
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
            actions = actions.child(
                design::button("git-review-back", label, cx)
                    .on_click(cx.listener(|view, _, window, cx| view.git_back(window, cx))),
            );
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
