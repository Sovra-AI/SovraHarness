//! Native GPUI renderer for AG-UI surfaces (`AgUiWidget`).
//!
//! Renders the "Building your personal AI..." live progress checklist card matching the
//! reference screenshot, as well as `ClarifyChips` and `SurfaceCard` widgets emitted
//! by `adk-ui`.

use gpui_kit::assets::IconName; // full Lucide catalog; component::IconName is a small subset
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::{AgUiWidget, BuildStep, BuildStepState, ClarifyChip};

use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

/// Agents write Markdown everywhere, so text they put in a card renders the same
/// way as the reply above it instead of showing raw `**` and list markers.
/// It inherits the caller's text role and grows with its card rather than scrolling.
pub(crate) fn agent_markdown(
    id: impl Into<gpui_kit::ElementId>,
    text: &str,
) -> gpui_kit::component::text::TextView {
    gpui_kit::component::text::TextView::markdown(id, text.to_owned())
        .selectable(true)
        .scrollable(false)
}

/// Screen readers should hear the words, not the Markdown punctuation around them.
pub(crate) fn spoken_markdown(text: &str) -> String {
    text.replace(['*', '`'], "")
}

/// Borrowed media playback state and preview caches passed to inline chat widgets.
pub(crate) struct MediaRenderContext<'a> {
    pub(crate) playback: &'a sovra_core::media_playback::MediaPlaybackState,
    pub(crate) preview_cache:
        &'a std::collections::HashMap<String, sovra_core::media_playback::LoadedMediaPreview>,
    pub(crate) inline_images:
        &'a std::collections::HashMap<String, std::sync::Arc<gpui_kit::Image>>,
}

pub(crate) fn render_agui_widget(
    widget: &AgUiWidget,
    index: usize,
    artifacts: &sovra_core::artifacts::ArtifactLibrary,
    media: &MediaRenderContext<'_>,
    pi: &crate::raspberry_pi_gpio_view::PiChatPresentation,
    maps: &std::rc::Rc<std::cell::RefCell<crate::map_view::MapState>>,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let deployments = &artifacts.deployments;
    match widget {
        AgUiWidget::GpioDiagram { board_id } => {
            crate::raspberry_pi_gpio_view::render_chat_diagram(board_id, index, pi, cx)
        }
        AgUiWidget::RaspberryPi {
            service_id,
            board_id,
        } => crate::raspberry_pi_gpio_view::render_chat_card(service_id, board_id, index, pi, cx),
        AgUiWidget::CodeWriting { .. } => design::button(("show-code", index), "Show code", cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.show_code_panel(true, cx)))
            .into_any_element(),
        AgUiWidget::Components { components, .. } => {
            crate::native_surface::render_surface(components, index, maps, cx)
        }
        AgUiWidget::BuildProgress {
            title,
            subtitle,
            steps,
            footer_quote,
        } => render_build_progress(title, subtitle, steps, footer_quote, cx).into_any_element(),
        AgUiWidget::ClarifyChips { question, chips } => {
            render_clarify_chips(question, chips, index, cx).into_any_element()
        }
        AgUiWidget::SurfaceCard {
            surface_id,
            title,
            summary,
        } => render_surface_card(surface_id, title, summary, cx).into_any_element(),
        AgUiWidget::TeamActivity(activity) => {
            render_team_activity(activity, index, cx).into_any_element()
        }
        AgUiWidget::ResearchBoard(board) => {
            render_research_board(board, index, cx).into_any_element()
        }
        // The chat draws the log at the top of its reply; this is only a fallback.
        AgUiWidget::WorkLog(work) => {
            crate::work_log::render(work, index, None, cx).into_any_element()
        }
        AgUiWidget::ArtifactSaved {
            artifact_id,
            title,
            artifact_kind,
        } => {
            let running = deployments.get(artifact_id).map(String::as_str);
            let saved = artifacts.get(artifact_id);
            let cached = media.preview_cache.get(artifact_id);
            render_artifact_saved(
                artifact_id,
                title,
                *artifact_kind,
                running,
                saved,
                cached,
                index,
                cx,
            )
            .into_any_element()
        }
        AgUiWidget::MediaItem(item) => crate::widgets::media_card::render_media_card(
            item,
            index,
            media.playback,
            media.preview_cache.get(&item.id),
            media.inline_images.get(&item.id).cloned(),
            cx,
        ),
        AgUiWidget::Pool(card) => crate::pool_card::render(card, index, cx).into_any_element(),
        AgUiWidget::CodeOffer(offer) => render_code_offer(offer, index, cx).into_any_element(),
        // Drawn by the chat, which holds what has been chosen so far.
        AgUiWidget::ScreenQuestions(_)
        | AgUiWidget::WorkflowPlan(_)
        | AgUiWidget::WorkflowRun(_) => div().into_any_element(),
        AgUiWidget::ConnectorSetup(setup) => {
            render_connector_setup_card(setup, index, cx).into_any_element()
        }
    }
}

/// Renders an AG-UI connector install/connect prompt and live step progress card.
pub(crate) fn render_connector_setup_card(
    setup: &sovra_core::skills::ConnectorSetup,
    index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    use sovra_core::skills::{ConnectorId, ConnectorPhase, ConnectorStepState};
    let t = design::tokens(cx);
    let theme = cx.theme();
    let badge_color = match setup.phase {
        ConnectorPhase::Connected => t.accent.green,
        ConnectorPhase::Installing => t.accent.violet,
        ConnectorPhase::Failed => theme.danger,
        ConnectorPhase::NeedsSetup => t.accent.amber,
        ConnectorPhase::NotConnected => t.text_secondary,
    };
    let status_label = match setup.phase {
        ConnectorPhase::Connected => "Ready to use".to_owned(),
        ConnectorPhase::Installing => match setup.percent {
            Some(pct) => format!("Setting up · {pct}%"),
            None => "Setting up…".to_owned(),
        },
        ConnectorPhase::NeedsSetup => "Needs setup".to_owned(),
        ConnectorPhase::Failed => "Setup failed".to_owned(),
        ConnectorPhase::NotConnected => "Not connected".to_owned(),
    };
    let header_icon = match setup.phase {
        ConnectorPhase::Connected => IconName::Check,
        ConnectorPhase::Installing => IconName::LoaderCircle,
        ConnectorPhase::Failed => IconName::X,
        ConnectorPhase::NeedsSetup | ConnectorPhase::NotConnected => IconName::Plug,
    };
    let connector_id = ConnectorId::from_slug(&setup.id);
    let can_primary =
        !setup.ready && setup.can_install_in_chat && setup.phase != ConnectorPhase::Installing;
    let primary_label = if setup.phase == ConnectorPhase::Failed {
        "Try again".to_owned()
    } else {
        setup.action_label.clone()
    };

    let mut card = v_flex()
        .id(("agui-connector-setup-card", index))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("{}: {status_label}", setup.title))
        .w_full()
        .max_w(t.layout.card_max_width)
        .min_w_0()
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.medium)
        .gap(t.space.small)
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    h_flex()
                        .size(t.layout.control_height)
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(t.radius.pill)
                        .border_2()
                        .border_color(badge_color)
                        .bg(t.subtle)
                        .child(design::status_icon(header_icon, |icon| {
                            icon.small().text_color(badge_color)
                        })),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(t.space.hair)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .min_w_0()
                                .child(setup.title.clone()),
                        )
                        .child(
                            div()
                                .id(("connector-setup-status", index))
                                .test_support()
                                .role(Role::Status)
                                .aria_label(status_label.clone())
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(badge_color)
                                .child(status_label),
                        ),
                ),
        )
        .child(
            div()
                .sovra_text(TextRole::Body, cx)
                .min_w_0()
                .child(setup.summary.clone()),
        );

    if setup.phase == ConnectorPhase::Installing {
        let pct = setup.percent.unwrap_or(50).min(100);
        let ratio = f32::from(pct) / 100.0;
        card = card.child(
            div()
                .id(("connector-setup-progress", index))
                .test_support()
                .w_full()
                .h(t.space.compact)
                .rounded(t.radius.pill)
                .bg(t.subtle)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(gpui_kit::relative(ratio))
                        .rounded(t.radius.pill)
                        .bg(t.accent.violet),
                ),
        );
    }

    if !setup.ready && !setup.steps.is_empty() {
        let mut steps_col = v_flex().w_full().min_w_0().gap(t.space.compact);
        for (step_idx, step) in setup.steps.iter().enumerate() {
            let (icon, color, spoken_state) = match step.state {
                ConnectorStepState::Completed => (IconName::Check, t.accent.green, "Done"),
                ConnectorStepState::InProgress => {
                    (IconName::LoaderCircle, t.accent.violet, "In progress")
                }
                ConnectorStepState::Failed => (IconName::X, theme.danger, "Failed"),
                ConnectorStepState::Pending => (IconName::Circle, t.text_secondary, "Waiting"),
            };
            let mut row_text = v_flex().flex_1().min_w_0().gap(t.space.hair).child(
                div()
                    .sovra_text(TextRole::Body, cx)
                    .min_w_0()
                    .child(step.label.clone()),
            );
            if !step.detail.is_empty() {
                row_text = row_text.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .min_w_0()
                        .child(step.detail.clone()),
                );
            }
            steps_col = steps_col.child(
                h_flex()
                    .id(("connector-setup-step", index * 100 + step_idx))
                    .test_support()
                    .role(Role::Group)
                    .aria_label(format!("{}: {spoken_state}", step.label))
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(design::status_icon(icon, |ic| ic.small().text_color(color)))
                    .child(row_text),
            );
        }
        card = card
            .child(div().h(t.layout.hairline).w_full().bg(theme.border))
            .child(steps_col);
    }

    if let Some(error) = &setup.error {
        card = card.child(
            div()
                .id(("connector-setup-error", index))
                .test_support()
                .role(Role::Alert)
                .aria_label(error.clone())
                .sovra_text(TextRole::Caption, cx)
                .text_color(theme.danger)
                .child(error.clone()),
        );
    }

    if !setup.ready
        && let Some(id) = connector_id
    {
        let mut actions = h_flex().w_full().flex_wrap().gap(t.space.small);
        if can_primary {
            actions = actions.child(
                design::primary_button(
                    ("connector-setup-install", index),
                    primary_label.clone(),
                    cx,
                )
                .accessibility_label(format!("{primary_label} for {}", setup.title))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.start_connector_install(id, cx);
                })),
            );
        }
        let fallback_label = setup.fallback_label.clone();
        actions = actions.child(
            design::button(
                ("connector-setup-fallback", index),
                fallback_label.clone(),
                cx,
            )
            .ghost()
            .accessibility_label(format!("{fallback_label} for {}", setup.title))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.open_connector_fallback(id, window, cx);
            })),
        );
        card = card.child(actions);
    }

    card
}

/// The chat helper's offer to carry on in Code: what it understood, the board it
/// is for, and one button that goes to Code's Start page to choose where to save it.
fn render_code_offer(
    offer: &sovra_core::code::entry::CodeOffer,
    index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let project = offer.project();
    let what = match &project.request {
        Some(request) => request.chars().take(200).collect::<String>(),
        None => "A new project".to_owned(),
    };
    let board = project
        .device
        .map_or_else(String::new, |device| format!("For your {}. ", device.name));
    let detail = format!("{board}You choose where it is saved, then the coding helper starts.");
    h_flex()
        .id(("code-offer", index))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("Start in Code: {what}. {detail}"))
        .w_full()
        .max_w(t.layout.card_max_width)
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .p(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(Icon::new(IconName::Code).text_color(cx.theme().primary))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .whitespace_normal()
                        .child(what),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .whitespace_normal()
                        .child(detail),
                ),
        )
        .child(
            design::primary_button(("code-offer-open", index), "Open in Code", cx)
                .small()
                .icon(Icon::new(IconName::Code))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let chat_pi = shell.chat_pi_reference();
                    shell.route_project(project.clone(), chat_pi.as_ref(), cx);
                })),
        )
}

/// A team or research board that its turn left unfinished (the turn failed or
/// was stopped), as it should now read: stopped, with nobody still "answering".
/// `None` for every other widget.
pub(crate) fn stopped_board(widget: &AgUiWidget) -> Option<AgUiWidget> {
    const STOPPED: &str = "Stopped";
    match widget {
        AgUiWidget::TeamActivity(activity) if !activity.finished => {
            let mut activity = activity.clone();
            activity.stop(STOPPED);
            Some(AgUiWidget::TeamActivity(activity))
        }
        AgUiWidget::ResearchBoard(board) if !board.finished => {
            let mut board = board.clone();
            board.finish(STOPPED);
            Some(AgUiWidget::ResearchBoard(board))
        }
        _ => None,
    }
}

/// In-chat research kanban (waiting / working / done) for a deep-research run.
fn render_research_board(
    board: &sovra_core::ResearchBoard,
    index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    use sovra_core::{ResearchGoalState, ResearchPhase};
    let t = design::tokens(cx);
    let theme = cx.theme();
    let (primary, success, muted, danger) = (
        theme.primary,
        theme.success,
        theme.muted_foreground,
        theme.danger,
    );
    let lanes = board.lanes();
    let heading = match board.phase {
        ResearchPhase::Planning => "Research · planning".to_owned(),
        ResearchPhase::Researching => "Research · working".to_owned(),
        ResearchPhase::Writing => "Research · writing document".to_owned(),
        ResearchPhase::Done => "Research · done".to_owned(),
    };
    let goal_count = board.goals.len();
    let has_failed = board
        .goals
        .iter()
        .any(|goal| goal.state == ResearchGoalState::Failed);
    let mut card = v_flex()
        .id(("research-board", index))
        .test_support()
        .w_full()
        .min_w_0()
        .max_w(t.layout.card_max_width)
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.medium)
        .gap(t.space.small)
        .child(
            h_flex()
                .gap(t.space.small)
                .items_center()
                .child(Icon::new(IconName::Search).small().text_color(primary))
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .min_w_0()
                        .text_ellipsis()
                        .child(heading),
                ),
        )
        .child(
            div()
                .id(("research-board-title", index))
                .test_support()
                .sovra_text(TextRole::Body, cx)
                .min_w_0()
                .child(board.title.clone()),
        )
        .child(
            div()
                .id(("research-board-status", index))
                .test_support()
                .aria_label(board.status.clone())
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(board.status.clone()),
        )
        .child(
            h_flex()
                .id(("research-board-lanes", index))
                .test_support()
                .w_full()
                .flex_wrap()
                .gap(t.space.small)
                .items_start()
                .children([
                    render_research_lane("waiting", "Waiting", &lanes.waiting, muted, index, cx),
                    render_research_lane("working", "Working", &lanes.working, primary, index, cx),
                    render_research_lane("done", "Done", &lanes.done, success, index, cx),
                ]),
        );
    if goal_count > 0 {
        card = card.child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(format!("{goal_count} goals · helpers work side by side")),
        );
    }
    if has_failed {
        card = card.child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(danger)
                .child("Some goals could not finish — the document uses what was found."),
        );
    }
    card
}

fn render_research_lane(
    lane_id: &'static str,
    label: &'static str,
    goals: &[&sovra_core::ResearchGoal],
    accent: gpui_kit::Hsla,
    board_index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    use sovra_core::ResearchGoalState;
    let cards: Vec<gpui_kit::AnyElement> = goals
        .iter()
        .enumerate()
        .map(|(goal_index, goal)| {
            let state_label = match goal.state {
                ResearchGoalState::Waiting => "Waiting",
                ResearchGoalState::Working => "Looking into…",
                ResearchGoalState::Done => "Done",
                ResearchGoalState::Failed => "Couldn't finish",
            };
            {
                let mut card = kanban_card(
                    gpui_kit::SharedString::from(format!(
                        "research-goal-{lane_id}-{board_index}-{goal_index}"
                    )),
                    cx,
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .min_w_0()
                        .child(goal.text.clone()),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(accent)
                        .child(state_label),
                );
                if !goal.note.is_empty() {
                    card = card.child(
                        div()
                            .id(gpui_kit::SharedString::from(format!(
                                "research-goal-note-{lane_id}-{board_index}-{goal_index}"
                            )))
                            .test_support()
                            .aria_label(goal.note.clone())
                            .min_w_0()
                            .sovra_text(TextRole::Caption, cx)
                            .child(goal.note.clone()),
                    );
                }
                card.test_support().into_any_element()
            }
        })
        .collect();
    kanban_lane(
        gpui_kit::SharedString::from(format!("research-lane-{lane_id}-{board_index}")),
        label,
        goals.len(),
        accent,
        cards,
        cx,
    )
}

/// One column of an in-chat kanban board (research goals, team members): a
/// coloured heading with a count, then its cards. Lanes prefer
/// `kanban_lane_width` and wrap into a stack when the pane is narrower.
fn kanban_lane(
    id: gpui_kit::SharedString,
    label: &str,
    count: usize,
    accent: gpui_kit::Hsla,
    cards: Vec<gpui_kit::AnyElement>,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .test_support()
        .prefer_width(t.layout.kanban_lane_width)
        .gap(t.space.compact)
        .child(
            h_flex()
                .gap(t.space.compact)
                .items_center()
                .child(
                    div()
                        .size(t.layout.icon_small)
                        .rounded(t.radius.pill)
                        .bg(accent),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(format!("{label} · {count}")),
                ),
        )
        .children(cards)
}

/// A card inside a [`kanban_lane`]; callers add `.test_support()` last.
fn kanban_card(
    id: gpui_kit::SharedString,
    cx: &Context<Shell>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .px(t.space.small)
        .py(t.space.compact)
        .rounded(t.radius.card)
        .border_1()
        .border_color(t.material_border)
        .bg(t.subtle)
}

/// The live team card (AG-UI `ACTIVITY_SNAPSHOT`, `activityType: "sovra.team"`):
/// who is on it, who is speaking, who passed, in plain words.
fn render_team_activity(
    activity: &sovra_core::teams::TeamActivity,
    index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let (primary, success, muted) = (theme.primary, theme.success, theme.muted_foreground);
    let lanes = activity.lanes();
    v_flex()
        .id(("team-activity", index))
        .test_support()
        .w_full()
        .max_w(t.layout.card_max_width)
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.medium)
        .gap(t.space.small)
        .child(
            h_flex()
                .gap(t.space.small)
                .items_center()
                .child(Icon::new(IconName::Users).small().text_color(primary))
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(if activity.finished {
                            "Your team".to_owned()
                        } else {
                            format!(
                                "Your team · round {} of {}",
                                activity.round, activity.max_rounds
                            )
                        }),
                ),
        )
        .child(
            div()
                .id(("team-activity-status", index))
                .test_support()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(activity.status.clone()),
        )
        .when(activity.speaking_count() > 1, |card| {
            card.child(
                div()
                    .id(("team-activity-parallel", index))
                    .test_support()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(primary)
                    .child(format!(
                        "{} answering side by side",
                        activity.speaking_count()
                    )),
            )
        })
        .child(
            h_flex()
                .id(("team-board", index))
                .test_support()
                .w_full()
                .flex_wrap()
                .gap(t.space.small)
                .items_start()
                .children([
                    team_lane("waiting", "Waiting", &lanes.waiting, muted, index, cx),
                    team_lane("working", "Working", &lanes.working, primary, index, cx),
                    team_lane("done", "Done", &lanes.done, success, index, cx),
                ]),
        )
}

/// The live team board docked above the chat box while a team turn runs: the
/// same Waiting / Working / Done lanes as the in-chat card, as compact chips, so
/// it stays in view while replies stream into the chat.
pub(crate) fn render_docked_team_board(
    activity: &sovra_core::teams::TeamActivity,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let (primary, success, muted) = (theme.primary, theme.success, theme.muted_foreground);
    let lanes = activity.lanes();
    let together = activity.speaking_count();
    let round = if together > 1 {
        format!(
            "Round {} of {} · {together} side by side",
            activity.round, activity.max_rounds
        )
    } else {
        format!("Round {} of {}", activity.round, activity.max_rounds)
    };
    v_flex()
        .id("team-dock")
        .test_support()
        .aria_label(gpui_kit::SharedString::from(format!(
            "Your team, live: {}",
            activity.status
        )))
        .w_full()
        .min_w_0()
        .max_h(t.layout.team_dock_max_height)
        .overflow_y_scroll()
        .gap(t.space.compact)
        .px(t.space.small)
        .py(t.space.compact)
        .rounded(t.radius.card)
        .border_1()
        .border_color(t.material_border)
        .bg(t.subtle)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .items_center()
                .child(Icon::new(IconName::Users).small().text_color(primary))
                .child(
                    div()
                        .id("team-dock-status")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_ellipsis()
                        .child(activity.status.clone()),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(round),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(t.space.small)
                .items_start()
                .children([
                    dock_lane("waiting", "Waiting", &lanes.waiting, muted, cx),
                    dock_lane("working", "Working", &lanes.working, primary, cx),
                    dock_lane("done", "Done", &lanes.done, success, cx),
                ]),
        )
}

fn dock_lane(
    lane_id: &'static str,
    label: &'static str,
    members: &[&sovra_core::teams::SpeakerProgress],
    accent: gpui_kit::Hsla,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    use sovra_core::teams::SpeakerState;
    let t = design::tokens(cx);
    let chips = members.iter().enumerate().map(|(index, row)| {
        let state = match row.state {
            SpeakerState::Waiting => "waiting",
            SpeakerState::Speaking => "answering",
            SpeakerState::Done => "done",
            SpeakerState::Passed => "nothing to add",
            SpeakerState::Failed => "couldn't answer",
        };
        let detail = row.doing.as_deref().unwrap_or(state);
        // One helper can answer two jobs at once, so the second chip needs
        // its own id. A single chip keeps the id the live-board test looks up.
        let repeated = members
            .iter()
            .filter(|other| other.member_id == row.member_id)
            .count()
            > 1;
        let chip_id = if repeated {
            format!("team-dock-{lane_id}-{index}-{}", row.member_id)
        } else {
            format!("team-dock-{lane_id}-{}", row.member_id)
        };
        h_flex()
            .id(gpui_kit::SharedString::from(chip_id))
            .test_support()
            .aria_label(gpui_kit::SharedString::from(format!(
                "{}: {detail}",
                row.name
            )))
            .min_w_0()
            .gap(t.space.hair)
            .items_center()
            .px(t.space.compact)
            .rounded(t.radius.pill)
            .border_1()
            .border_color(accent)
            .child(crate::chat_view::member_avatar(
                &row.icon,
                t.layout.icon_small,
                cx,
            ))
            .child(
                div()
                    .min_w_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_ellipsis()
                    .child(match &row.doing {
                        Some(doing) => format!("{} · {doing}", row.name),
                        None => row.name.clone(),
                    }),
            )
    });
    v_flex()
        .id(gpui_kit::SharedString::from(format!(
            "team-dock-lane-{lane_id}"
        )))
        .test_support()
        .prefer_width(t.layout.kanban_lane_width)
        .gap(t.space.hair)
        .child(
            h_flex()
                .gap(t.space.compact)
                .items_center()
                .child(div().size(t.space.small).rounded(t.radius.pill).bg(accent))
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(format!("{label} · {}", members.len())),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(t.space.compact)
                .children(chips),
        )
}

fn team_lane(
    lane_id: &'static str,
    label: &'static str,
    members: &[&sovra_core::teams::SpeakerProgress],
    accent: gpui_kit::Hsla,
    board: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    use sovra_core::teams::SpeakerState;
    let t = design::tokens(cx);
    let theme = cx.theme();
    let (primary, success, muted, danger) = (
        theme.primary,
        theme.success,
        theme.muted_foreground,
        theme.danger,
    );
    let cards: Vec<gpui_kit::AnyElement> = members
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let (state, colour) = match row.state {
                SpeakerState::Waiting => ("Waiting", muted),
                SpeakerState::Speaking => ("Answering…", primary),
                SpeakerState::Done => ("Done", success),
                SpeakerState::Passed => ("Nothing to add", muted),
                SpeakerState::Failed => ("Couldn't answer", danger),
            };
            let repeated = members
                .iter()
                .filter(|other| other.member_id == row.member_id)
                .count()
                > 1;
            let card_id = if repeated {
                format!("team-member-{lane_id}-{board}-{index}-{}", row.member_id)
            } else {
                format!("team-member-{lane_id}-{board}-{}", row.member_id)
            };
            let mut card = kanban_card(gpui_kit::SharedString::from(card_id), cx)
                .aria_label(gpui_kit::SharedString::from(format!(
                    "{}, {}: {state}",
                    row.name, row.role
                )))
                .child(
                    h_flex()
                        .gap(t.space.compact)
                        .items_center()
                        .min_w_0()
                        .child(crate::chat_view::member_avatar(
                            &row.icon,
                            t.layout.icon_medium,
                            cx,
                        ))
                        .child(
                            v_flex()
                                .min_w_0()
                                .child(
                                    div()
                                        .sovra_text(TextRole::Caption, cx)
                                        .text_ellipsis()
                                        .child(row.name.clone()),
                                )
                                .child(
                                    div()
                                        .sovra_text(TextRole::Caption, cx)
                                        .text_color(t.text_secondary)
                                        .text_ellipsis()
                                        .child(row.role.clone()),
                                ),
                        ),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(colour)
                        .child(state),
                );
            if let Some(doing) = &row.doing {
                card = card.child(
                    div()
                        .min_w_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .text_ellipsis()
                        .child(doing.clone()),
                );
            }
            if row.steps > 0 {
                card = card.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(format!(
                            "{} {}",
                            row.steps,
                            if row.steps == 1 { "step" } else { "steps" }
                        )),
                );
            }
            card.test_support().into_any_element()
        })
        .collect();
    kanban_lane(
        gpui_kit::SharedString::from(format!("team-lane-{lane_id}-{board}")),
        label,
        members.len(),
        accent,
        cards,
        cx,
    )
}

/// In-chat listing of recalled saved details, driven from parsed citation tokens.
pub(crate) fn render_memory_recall_card(
    refs: &[sovra_core::MemoryCitationRef],
    message_index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    use sovra_core::{MemoryAction, MemoryCitationTarget};
    let t = design::tokens(cx);
    let primary = cx.theme().primary;
    v_flex()
        .id(("memory-recall-card", message_index))
        .test_support()
        .aria_label("Saved details")
        .w_full()
        .min_w_0()
        .max_w(t.layout.card_max_width)
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.medium)
        .gap(t.space.small)
        .child(
            h_flex()
                .gap(t.space.small)
                .items_center()
                .child(Icon::new(IconName::Bookmark).small().text_color(primary))
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("Saved details"),
                ),
        )
        .child(
            div()
                .id(("memory-recall-status", message_index))
                .test_support()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("Open a row to check the original."),
        )
        .children(refs.iter().enumerate().map(|(number, item)| {
            let action = match &item.target {
                MemoryCitationTarget::Fact(id) => MemoryAction::Inspect(id.clone()),
                MemoryCitationTarget::Source(id) => MemoryAction::InspectSource(id.clone()),
            };
            let title = if item.preview.is_empty() {
                format!("Saved source {}", number + 1)
            } else {
                item.preview.clone()
            };
            let spoken = spoken_markdown(&title);
            let open_label = format!("Open saved source {}", number + 1);
            h_flex()
                .id(("memory-recall-row", message_index * 10 + number))
                .test_support()
                .aria_label(spoken.clone())
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .px(t.space.small)
                .py(t.space.compact)
                .rounded(t.radius.card)
                .border_1()
                .border_color(t.material_border)
                .bg(t.subtle)
                .child(
                    div()
                        .id(("memory-recall-preview", message_index * 10 + number))
                        .test_support()
                        .aria_label(spoken)
                        .flex_1()
                        .min_w_0()
                        .sovra_text(TextRole::Caption, cx)
                        .child(agent_markdown(
                            gpui_kit::SharedString::from(format!(
                                "memory-recall-text-{message_index}-{number}"
                            )),
                            &title,
                        )),
                )
                .child(
                    design::button(
                        (
                            gpui_kit::SharedString::from(format!(
                                "memory-citation-{message_index}"
                            )),
                            number,
                        ),
                        "Open",
                        cx,
                    )
                    .small()
                    .accessibility_label(open_label)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.open_memory_source(action.clone(), cx);
                    })),
                )
        }))
}

/// An agent saved something with `save_artifact`: a card to open or expand it.
#[allow(clippy::too_many_arguments)]
fn render_artifact_saved(
    artifact_id: &str,
    title: &str,
    kind: sovra_core::artifacts::ArtifactKind,
    running: Option<&str>,
    saved: Option<&sovra_core::artifacts::Artifact>,
    cached_preview: Option<&sovra_core::media_playback::LoadedMediaPreview>,
    index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let id = artifact_id.to_owned();
    let media_item = saved.map_or_else(
        || {
            sovra_core::chat_media::ChatMediaItem::from_artifact_saved(
                artifact_id.to_owned(),
                title.to_owned(),
                kind,
            )
        },
        crate::widgets::media_card::item_from_artifact,
    );
    let preview_text = cached_preview
        .and_then(|p| p.text.as_deref())
        .or(media_item.preview_text.as_deref());
    let inline_preview = preview_text
        .filter(|text| !text.trim().is_empty())
        .map(|text| {
            use sovra_core::chat_media::ChatMediaKind;
            match media_item.media_kind {
                ChatMediaKind::Table => {
                    if let Some((headers, rows)) =
                        crate::widgets::media_card::parse_table_data(text, 5, 6)
                    {
                        crate::widgets::media_card::render_table_grid(
                            &headers,
                            &rows,
                            &format!("artifact-saved-table-{index}"),
                            cx,
                        )
                    } else {
                        div()
                            .w_full()
                            .max_h(t.media.inline_preview_max_height)
                            .overflow_hidden()
                            .child(crate::artifacts_view::coloured_source("csv", text, cx))
                            .into_any_element()
                    }
                }
                ChatMediaKind::Code | ChatMediaKind::Webpage | ChatMediaKind::Diagram => {
                    let lang =
                        media_item
                            .language
                            .as_deref()
                            .unwrap_or(match media_item.media_kind {
                                ChatMediaKind::Webpage => "html",
                                ChatMediaKind::Diagram => "mermaid",
                                _ => "",
                            });
                    div()
                        .w_full()
                        .max_h(t.media.inline_preview_max_height)
                        .overflow_hidden()
                        .child(crate::artifacts_view::coloured_source(lang, text, cx))
                        .into_any_element()
                }
                ChatMediaKind::Document | ChatMediaKind::Pdf => {
                    let clipped = sovra_core::chat_media::ChatMediaItem::truncate_preview(text);
                    div()
                        .w_full()
                        .max_h(t.media.inline_preview_max_height)
                        .overflow_hidden()
                        .p(t.space.small)
                        .rounded(t.radius.small)
                        .bg(t.code_background)
                        .child(crate::widgets::media_card::safe_markdown(
                            ("artifact-saved-md", index),
                            &clipped,
                            cx,
                        ))
                        .into_any_element()
                }
                _ => div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(text.to_owned())
                    .into_any_element(),
            }
        });
    // Shown once the page is open, so the person sees where it is even when the
    // browser opened behind other windows.
    let address = running.map(|url| {
        let copy = url.to_owned();
        h_flex()
            .id(("artifact-saved-address", index))
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .child(
                div()
                    .min_w_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(format!("Open in your browser at {url}")),
            )
            .child(
                design::button(("artifact-saved-copy-link", index), "Copy link", cx)
                    .small()
                    .ghost()
                    .icon(Icon::new(IconName::Copy))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(copy.clone()));
                    }),
            )
    });
    let expand_item = media_item.clone();
    let expand_button = (kind != sovra_core::artifacts::ArtifactKind::Screen).then(|| {
        design::button(("artifact-saved-expand", index), "Expand", cx)
            .small()
            .ghost()
            .icon(Icon::new(IconName::Maximize2))
            .accessibility_label(format!("Expand {title}"))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.open_media_lightbox(expand_item.clone(), window, cx);
            }))
    });
    v_flex()
        .id(("artifact-saved", index))
        .test_support()
        .w_full()
        .max_w(t.media.card_max_width)
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    Icon::new(crate::artifacts_view::kind_icon(kind))
                        .text_color(cx.theme().primary),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .sovra_text(TextRole::Body, cx)
                                .text_ellipsis()
                                .child(title.to_owned()),
                        )
                        .child(
                            div()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(if kind == sovra_core::artifacts::ArtifactKind::Screen {
                                    "A screen made for you".to_owned()
                                } else {
                                    format!("{} saved to Artifacts", kind.label())
                                }),
                        )
                        .children(address),
                ),
        )
        .children(inline_preview)
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .child(if kind.info().opens_in_browser {
                    // A web page is meant to be seen in the browser, so that is the main button.
                    let open_id = id.clone();
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .child(
                            design::primary_button(
                                ("artifact-saved-browser", index),
                                "Open in browser",
                                cx,
                            )
                            .small()
                            .icon(Icon::new(IconName::ExternalLink))
                            .on_click(move |_, _, cx| {
                                if crate::remote_control_view::decline_phone_action(
                                    "Open webpages directly on your computer.",
                                    cx,
                                ) {
                                    return;
                                }
                                let _ = cx.global::<crate::RuntimeClient>().0.send(
                                    sovra_core::Command::Artifacts(
                                        sovra_core::artifacts::ArtifactCommand::Open {
                                            id: open_id.clone(),
                                        },
                                    ),
                                );
                            }),
                        )
                        .child(
                            design::button(("artifact-saved-open", index), "See in Artifacts", cx)
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    shell.open_artifact(&id, cx);
                                })),
                        )
                        .into_any_element()
                } else {
                    design::button(("artifact-saved-open", index), "Open", cx)
                        .small()
                        .on_click(cx.listener(move |shell, _, _, cx| shell.open_artifact(&id, cx)))
                        .into_any_element()
                })
                .children(expand_button),
        )
}

fn render_build_progress(
    title: &str,
    subtitle: &str,
    steps: &[BuildStep],
    footer_quote: &str,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let all_done = steps.iter().all(|s| s.state == BuildStepState::Completed);

    v_flex()
        .id("agui-build-progress-card")
        .test_support()
        .w_full()
        .max_w(t.layout.card_max_width)
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.medium)
        .gap(t.space.small)
        .child(
            h_flex()
                .items_center()
                .gap(t.space.small)
                .child(progress_ring_badge(all_done, cx))
                .child(
                    v_flex()
                        .gap(t.space.hair)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(title.to_owned()),
                        )
                        .child(
                            div()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(subtitle.to_owned()),
                        ),
                ),
        )
        .child(div().h(t.layout.hairline).w_full().bg(theme.border))
        .child(
            v_flex()
                .gap(t.space.compact)
                .children(steps.iter().map(|step| render_step_row(step, cx))),
        )
        .child(
            div()
                .w_full()
                .pt(t.space.compact)
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(footer_quote.to_owned()),
        )
}

fn progress_ring_badge(all_done: bool, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let ring_color = if all_done {
        t.accent.green
    } else {
        t.accent.violet
    };
    let icon = if all_done {
        IconName::Check
    } else {
        IconName::LoaderCircle
    };
    h_flex()
        .size(t.layout.control_height)
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(t.radius.pill)
        .border_2()
        .border_color(ring_color)
        .bg(t.subtle)
        .child(design::status_icon(icon, |icon| {
            icon.small().text_color(ring_color)
        }))
}

fn render_step_row(step: &BuildStep, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (icon_name, badge_color, text_color) = match step.state {
        BuildStepState::Completed => (IconName::Check, t.accent.violet, cx.theme().foreground),
        BuildStepState::InProgress => (IconName::LoaderCircle, t.accent.indigo, t.text_secondary),
        BuildStepState::Pending => (
            IconName::Circle,
            cx.theme().muted_foreground,
            cx.theme().muted_foreground,
        ),
    };

    h_flex()
        .items_center()
        .gap(t.space.small)
        .py(t.space.hair)
        .child(
            h_flex()
                .size(t.layout.icon_small)
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(t.radius.pill)
                .bg(t.nav_active_background)
                .child(design::status_icon(icon_name, |icon| {
                    icon.xsmall().text_color(badge_color)
                })),
        )
        .child(
            div()
                .sovra_text(TextRole::Body, cx)
                .text_color(text_color)
                .child(step.label.clone()),
        )
}

fn render_clarify_chips(
    question: &str,
    chips: &[ClarifyChip],
    widget_idx: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .sovra_surface(Surface::Subtle, cx)
        .p(t.space.small)
        .gap(t.space.compact)
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(agent_markdown(
                    ("agui-clarify-question", widget_idx),
                    question,
                )),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .children(chips.iter().enumerate().map(|(chip_idx, chip)| {
                    let prompt = chip.prompt.clone();
                    let label = chip.label.clone();
                    design::button(("agui-chip", widget_idx * 100 + chip_idx), label, cx)
                        .small()
                        .rounded(t.radius.pill)
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.send_prompt_text(&prompt, window, cx);
                        }))
                })),
        )
}

fn render_surface_card(
    surface_id: &str,
    title: &str,
    summary: &str,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .sovra_surface(Surface::Subtle, cx)
        .p(t.space.small)
        .gap(t.space.compact)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(cx.theme().link)
                        .child(format!("ag_ui · {surface_id}")),
                ),
        )
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(agent_markdown(
                    gpui_kit::SharedString::from(format!("agui-surface-summary-{surface_id}")),
                    summary,
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::stopped_board;
    use sovra_core::AgUiWidget;
    use sovra_core::teams::{TeamActivity, default_team};

    #[test]
    fn a_board_left_unfinished_reads_as_stopped() {
        let members = default_team();
        let speaker = members[1].id.clone();
        let live = AgUiWidget::TeamActivity(TeamActivity::new(1, &members, &[speaker]));
        let Some(AgUiWidget::TeamActivity(stopped)) = stopped_board(&live) else {
            panic!("an unfinished team board is shown as stopped");
        };
        assert!(stopped.finished);
        assert_eq!(stopped.status, "Stopped");
        assert_eq!(stopped.speaking_count(), 0);
        // A finished board, and any other widget, is drawn as it is.
        assert!(stopped_board(&AgUiWidget::TeamActivity(stopped)).is_none());
    }
}
