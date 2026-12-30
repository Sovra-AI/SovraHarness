//! A chat can select what to record. Only a direct local press starts capture.
use super::*;
use sovra_core::projects::{
    RecordingCommand as Action, RecordingPhase as Phase, RecordingSource as Source,
};

pub(super) fn local(action: Action, cx: &mut App) {
    if crate::remote_control_view::is_remote_input(cx) {
        return;
    }
    send(ProjectCommand::Recording(action), cx);
}

fn local_in(action: Action, view: &mut ProjectsView, cx: &mut Context<ProjectsView>) {
    if crate::remote_control_view::is_remote_input(cx) {
        view.say("Use your computer to record or play recordings.".into(), cx);
        return;
    }
    send(ProjectCommand::Recording(action), cx);
}

impl ProjectsView {
    pub(super) fn recording_panel(
        &self,
        shown: &Shown,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let status = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.projects.recording.clone());
        let active = status.as_ref().is_some_and(|s| s.phase.active());
        let selected = self.recording_source;
        let id = project.id.clone();
        let open = id.clone();
        let library = id.clone();
        let explanation = match selected {
            Source::Microphone => "Records voices and sounds near your default microphone.",
            Source::System => {
                "Records all sound playing through your computer, including alerts. Your microphone is off for this recording."
            }
            Source::Screen => {
                "Records the desktop, including messages and alerts, without sound. Close private windows first."
            }
        };
        let failed = shown.recording_notice.clone().or_else(|| {
            status
                .as_ref()
                .filter(|s| s.id == project.id)
                .and_then(|s| match &s.phase {
                    Phase::Failed(error) => Some(format!("{} · {error}", s.source.label())),
                    _ => None,
                })
        });
        let result = status
            .filter(|s| s.id == project.id)
            .and_then(|s| match s.phase {
                Phase::Saved(_) => Some("Saved in this project’s Artifacts."),
                Phase::Cancelled => Some("Recording discarded."),
                _ => None,
            });
        let sources = [
            ("record-mic", Source::Microphone),
            ("record-output", Source::System),
            ("record-screen", Source::Screen),
        ]
        .map(|(key, source)| {
            design::in_sight(
                design::button(key, source.label(), cx)
                    .ghost()
                    .disabled(active)
                    .selected(selected == source)
                    .toggled(selected == source)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.recording_source = source;
                        cx.notify();
                    })),
            )
        });
        v_flex()
            .id("record-options")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "record-heading",
                "New recording",
                Vec::new(),
                cx,
            ))
            .children(
                failed.map(|message| parts::problem("project-recording-notice", message, None, cx)),
            )
            .child(parts::field(
                "What would you like to record?",
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .children(sources),
                cx,
            ))
            .child(caption("record-description", explanation, cx))
            .child(caption(
                "record-consent",
                "Get everyone’s permission first. The recording stays on this computer in Artifacts. Chats and groups can’t access it. Recording stops and saves when you close the window or reach 2 hours or 1 GB.",
                cx,
            ))
            .children(result.map(|message| caption("record-result", message, cx)))
            .when(active, |panel| {
                panel.child(caption(
                    "record-in-use",
                    "Use Stop and save at the top of the window before starting another recording.",
                    cx,
                ))
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(design::in_sight(design::resting(
                        design::action_button(
                            "record-start",
                            format!("Start recording · {}", selected.label()),
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.recording_source == selected
                                && view.open_id(cx).as_deref() == Some(&id)
                            {
                                local_in(
                                    Action::Start {
                                        id: id.clone(),
                                        source: selected,
                                    },
                                    view,
                                    cx,
                                );
                            }
                        })),
                        active,
                        cx,
                    )))
                    .child(design::in_sight(
                        design::calm_button("record-library", "View recordings", cx).on_click(
                            cx.listener(move |view, _, _, cx| view.recordings_now(&library, cx)),
                        ),
                    ))
                    .child(design::in_sight(
                        design::button("record-folder", "Open folder", cx)
                            .ghost()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                local_in(Action::OpenFolder { id: open.clone() }, view, cx);
                            })),
                    )),
            )
            .into_any_element()
    }
}

pub(crate) fn recording_banner(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let status = shell.state.projects.recording.as_ref()?;
    let label = match status.phase {
        Phase::Starting => "Starting recording…".to_owned(),
        Phase::Running(secs) => format!("Recording · {:02}:{:02}", secs / 60, secs % 60),
        Phase::Saving => "Finishing recording…".into(),
        Phase::Cancelled => return None,
        Phase::Saved(_) | Phase::Failed(_) => {
            let failed = matches!(status.phase, Phase::Failed(_));
            let (message, saved) = match &status.phase {
                Phase::Saved(_) => {
                    let project = shell
                        .state
                        .projects
                        .book
                        .get(&status.id)
                        .filter(|p| p.is_active());
                    (
                        project.map_or_else(
                            || "Recording saved on this computer.".to_owned(),
                            |p| format!("Recording saved in {} · Artifacts", p.name),
                        ),
                        project.is_some(),
                    )
                }
                Phase::Failed(error) => (error.clone(), false),
                _ => return None,
            };
            let id = status.id.clone();
            let t = design::tokens(cx);
            return Some(
                h_flex()
                    .id("recording-outcome")
                    .flex_wrap()
                    .test_support()
                    .w_full()
                    .flex_shrink_0()
                    .items_center()
                    .px(t.space.medium)
                    .py(t.space.compact)
                    .gap(t.space.small)
                    .bg(if failed {
                        t.board.failed_soft
                    } else {
                        t.board.done_soft
                    })
                    .child(
                        Icon::new(if failed {
                            IconName::CircleAlert
                        } else {
                            IconName::Check
                        })
                        .size(t.board.icon)
                        .flex_shrink_0()
                        .text_color(if failed {
                            t.board.failed
                        } else {
                            t.board.done
                        }),
                    )
                    .child(
                        div()
                            .id("recording-message")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(message.clone())
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(message),
                    )
                    .when(saved, |row| {
                        row.child(
                            design::calm_button("recording-open", "View in Artifacts", cx)
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    if !crate::remote_control_view::is_remote_input(cx)
                                        && shell.state.projects.recording.as_ref().is_some_and(
                                            |s| s.id == id && matches!(s.phase, Phase::Saved(_)),
                                        )
                                    {
                                        shell.open_project_recordings(&id, cx);
                                        shell.state.projects.recording = None;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(
                        design::button("recording-dismiss", "Dismiss", cx)
                            .ghost()
                            .on_click(cx.listener(|shell, _, _, cx| {
                                if shell
                                    .state
                                    .projects
                                    .recording
                                    .as_ref()
                                    .is_some_and(|s| !s.phase.active())
                                {
                                    shell.state.projects.recording = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .into_any_element(),
            );
        }
    };
    let name = shell
        .state
        .projects
        .book
        .get(&status.id)
        .map_or("Project", |p| p.name.as_str());
    let text = format!("{label} · {} · {name}", status.source.label());
    let t = design::tokens(cx);
    let busy = status.phase == Phase::Saving;
    let armed = PendingDelete::is(cx, PendingDelete::RECORDING);
    Some(
        h_flex()
            .id("recording-banner")
            .test_support()
            .w_full()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .px(t.space.medium)
            .py(t.space.compact)
            .gap(t.space.small)
            // Being recorded is not to be missed, in any theme and on any page.
            .bg(t.board.failed_soft)
            .child(
                Icon::new(IconName::CircleDot)
                    .size(t.board.icon)
                    .flex_shrink_0()
                    .text_color(t.board.failed),
            )
            .child(
                div()
                    .id("recording-elapsed")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(text),
            )
            .child(
                design::primary_button("record-stop", "Stop and save", cx)
                    .disabled(busy)
                    .on_click(cx.listener(|_, _, _, cx| local(Action::Stop, cx))),
            )
            .child(
                design::button(
                    "record-discard",
                    if armed { "Confirm discard" } else { "Discard" },
                    cx,
                )
                .ghost()
                .when(armed, |button| button.text_color(t.board.failed))
                .disabled(busy)
                .on_click(cx.listener(|shell, _, _, cx| {
                    if !crate::remote_control_view::is_remote_input(cx)
                        && shell.confirm_delete(PendingDelete::RECORDING.into(), cx)
                    {
                        local(Action::Cancel, cx);
                    }
                })),
            )
            .into_any_element(),
    )
}
