//! Deep research in chat: highlighted plan blueprint, auto-start review pause,
//! team & helper customization, live site/fact telemetry, optional board view,
//! and a compact docked bar while the run is active.

use std::collections::HashSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    div, relative,
};
use sovra_core::{
    AgUiWidget, Command, ResearchBoard, ResearchCommand, ResearchDepth, ResearchGoal,
    ResearchGoalKind, ResearchGoalState, ResearchHelperBadge, ResearchHelperMode,
    ResearchHelperOrigin, ResearchLaunchConfig, ResearchPhase, ResearchPreferences, ResearchSource,
    ResearchTeamSize, research::safe_source_url,
};

use crate::Shell;
use crate::agui_widgets::spoken_markdown;
use crate::chat_view::ChatPresentation;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};

// Keep the steps within reach without a second scroll area inside chat.
const LINKS_PER_PAGE: usize = 4;
const MAX_SITE_CHIPS: usize = 8;

/// Ephemeral per-run UI state for a deep-research card (never persisted).
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent ephemeral UI toggles for one research card"
)]
pub(crate) struct ResearchUiState {
    pub customize_open: bool,
    pub board_view: bool,
    pub finished_collapsed: bool,
    pub depth: ResearchDepth,
    pub team_size: ResearchTeamSize,
    pub helper_mode: ResearchHelperMode,
    pub selected_helpers: Vec<String>,
    pub disabled_goals: HashSet<String>,
    pub countdown_secs: Option<u8>,
    pub save_as_default: bool,
    pub focus_input: Option<Entity<InputState>>,
    pub paused_sent: bool,
    pub initialized: bool,
}

impl Default for ResearchUiState {
    fn default() -> Self {
        Self {
            customize_open: false,
            board_view: false,
            finished_collapsed: false,
            depth: ResearchDepth::Detailed,
            team_size: ResearchTeamSize::Auto,
            helper_mode: ResearchHelperMode::Auto,
            selected_helpers: Vec::new(),
            disabled_goals: HashSet::new(),
            countdown_secs: Some(10),
            save_as_default: false,
            focus_input: None,
            paused_sent: false,
            initialized: false,
        }
    }
}

impl ResearchUiState {
    fn from_board(board: &ResearchBoard) -> Self {
        Self {
            depth: board.depth,
            team_size: board.team_size,
            helper_mode: board.helper_mode,
            selected_helpers: board.selected_helpers.clone(),
            disabled_goals: board
                .goals
                .iter()
                .filter(|g| g.skipped)
                .map(|g| g.id.clone())
                .collect(),
            countdown_secs: board
                .countdown
                .as_ref()
                .map_or(Some(10), |c| (c.total_secs > 0).then_some(c.total_secs)),
            initialized: true,
            ..Self::default()
        }
    }

    fn ensure_input(
        &mut self,
        board: &ResearchBoard,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        if self.focus_input.is_none() {
            let initial = board.focus_note.clone();
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx)
                    .placeholder("Optional focus (e.g. UK prices in 2026, official studies only)");
                if !initial.is_empty() {
                    state.set_value(initial, window, cx);
                }
                state
            });
            self.focus_input = Some(input);
        }
    }

    fn launch_config(&self, board: &ResearchBoard, cx: &Context<Shell>) -> ResearchLaunchConfig {
        let enabled_goal_ids = board
            .goals
            .iter()
            .filter(|g| !self.disabled_goals.contains(&g.id))
            .map(|g| g.id.clone())
            .collect();
        let focus_note = self.focus_input.as_ref().map_or_else(
            || board.focus_note.clone(),
            |input| input.read(cx).value().trim().to_owned(),
        );
        ResearchLaunchConfig {
            depth: self.depth,
            team_size: self.team_size,
            helper_mode: self.helper_mode,
            selected_helpers: self.selected_helpers.clone(),
            enabled_goal_ids,
            focus_note,
            countdown_secs: self.countdown_secs,
            save_as_default: self.save_as_default,
        }
    }
}

/// Finds the active unfinished research board for the current chat, if any.
pub(crate) fn live_research_board(shell: &Shell) -> Option<(&ResearchBoard, usize)> {
    shell
        .state
        .messages
        .iter()
        .enumerate()
        .rev()
        .find_map(|(msg_idx, msg)| {
            msg.widgets.iter().find_map(|widget| match widget {
                AgUiWidget::ResearchBoard(board) if !board.finished => Some((board, msg_idx)),
                _ => None,
            })
        })
}

fn run_key(board: &ResearchBoard, index: usize) -> String {
    if board.run_id.is_empty() {
        format!("board-{index}")
    } else {
        board.run_id.clone()
    }
}

fn send_research(command: ResearchCommand, cx: &mut Context<Shell>) {
    let _ = cx
        .global::<crate::RuntimeClient>()
        .0
        .send(Command::Research(command));
}

fn ensure_paused(shell: &mut Shell, board: &ResearchBoard, key: &str, cx: &mut Context<Shell>) {
    let ui = shell
        .chat
        .research_ui
        .entry(key.to_owned())
        .or_insert_with(|| ResearchUiState::from_board(board));
    if !ui.initialized {
        *ui = ResearchUiState::from_board(board);
    }
    if board.phase == ResearchPhase::Reviewing
        && board.countdown.as_ref().is_some_and(|c| !c.paused)
        && !ui.paused_sent
        && !board.run_id.is_empty()
    {
        ui.paused_sent = true;
        send_research(
            ResearchCommand::PauseCountdown {
                session_id: shell.state.session_id.clone(),
                run_id: board.run_id.clone(),
            },
            cx,
        );
    }
}

/// Compact live bar docked above the composer while a deep-research run is active.
pub(crate) fn render_docked(
    board: &ResearchBoard,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let (primary, success, warning) = (theme.primary, theme.success, t.accent.amber);
    let reviewing = board.phase == ResearchPhase::Reviewing;
    let accent = if reviewing {
        warning
    } else if board.finished {
        success
    } else {
        primary
    };
    let sites = board_sites_count(board);
    let pages_read = board_pages_read_count(board);
    let domains = board_domains_count(board);
    let label = if let Some(countdown) = &board.countdown
        && reviewing
    {
        if countdown.paused {
            "Plan ready · paused".to_owned()
        } else {
            format!("Starting in {}s…", countdown.remaining_secs)
        }
    } else if !board.active_sites.is_empty() {
        format!(
            "Viewing {} · {pages_read} read · {sites} sites",
            board.active_sites.join(", ")
        )
    } else if sites > 0 {
        format!("{pages_read} read · {sites} sites · {domains} domains")
    } else {
        board.status.clone()
    };

    let board_clone = board.clone();
    let key = run_key(board, 0);
    let mut bar = h_flex()
        .id("research-dock")
        .test_support()
        .role(Role::Status)
        .aria_label(format!("Deep research live: {label}"))
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .px(t.space.small)
        .py(t.space.compact)
        .rounded(t.radius.card)
        .border_1()
        .border_color(accent.alpha(0.45))
        .bg(t.matte)
        .child(
            h_flex()
                .size(t.research_dot_or_badge_small())
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(t.radius.pill)
                .bg(accent.alpha(0.16))
                .child(design::status_icon(
                    if reviewing {
                        IconName::Clock
                    } else {
                        IconName::Search
                    },
                    |i| i.xsmall().text_color(accent),
                )),
        )
        .child(
            div()
                .id("research-dock-status")
                .test_support()
                .flex_1()
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .text_ellipsis()
                .child(label),
        );

    if reviewing && !board.run_id.is_empty() {
        let start_board = board_clone.clone();
        let start_key = key.clone();
        let pause_board = board_clone;
        let pause_key = key;
        if board.countdown.as_ref().is_some_and(|c| !c.paused) {
            bar = bar.child(
                design::button("research-dock-pause", "Pause", cx)
                    .xsmall()
                    .accessibility_label("Pause countdown")
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        ensure_paused(shell, &pause_board, &pause_key, cx);
                        shell.refresh_transcript(cx);
                    })),
            );
        }
        bar = bar.child(
            design::primary_button("research-dock-start", "Start now", cx)
                .xsmall()
                .accessibility_label("Start research now")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let config = shell.chat.research_ui.get(&start_key).map_or_else(
                        || {
                            ResearchUiState::from_board(&start_board)
                                .launch_config(&start_board, cx)
                        },
                        |ui| ui.launch_config(&start_board, cx),
                    );
                    send_research(
                        ResearchCommand::StartNow {
                            session_id: shell.state.session_id.clone(),
                            run_id: start_board.run_id.clone(),
                            config,
                        },
                        cx,
                    );
                })),
        );
    }
    bar
}

/// Main in-chat AG-UI deep-research card.
pub(crate) fn render(
    board: &ResearchBoard,
    index: usize,
    message: usize,
    chat: &ChatPresentation,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let key = run_key(board, index);
    let ui_snapshot = chat.research_ui.get(&key);
    let board_view = ui_snapshot.is_some_and(|ui| ui.board_view);
    let customize_open = ui_snapshot.is_some_and(|ui| ui.customize_open);
    let collapsed = board.finished && ui_snapshot.is_some_and(|ui| ui.finished_collapsed);

    let incomplete = matches!(
        board.status.as_str(),
        "Stopped" | "Research could not finish"
    ) || board
        .goals
        .iter()
        .any(|g| g.state == ResearchGoalState::Failed && !g.skipped);
    let (icon, accent) = match board.phase {
        ResearchPhase::Done if incomplete => (IconName::CircleAlert, theme.danger),
        ResearchPhase::Done => (IconName::CircleCheck, theme.success),
        ResearchPhase::Reviewing => (IconName::Clock, t.accent.amber),
        ResearchPhase::Planning | ResearchPhase::Researching | ResearchPhase::Writing => {
            (IconName::LoaderCircle, theme.primary)
        }
    };

    let active_helpers_count = board
        .goals
        .iter()
        .filter(|g| !g.skipped && g.kind == ResearchGoalKind::Research)
        .count();
    let team_badge = match board.team_size {
        ResearchTeamSize::Auto if active_helpers_count > 0 => {
            format!("{} · {active_helpers_count} helpers", board.depth.label())
        }
        ResearchTeamSize::Auto => format!("{} · Auto", board.depth.label()),
        ResearchTeamSize::Fixed(n) => {
            let word = if n == 1 { "helper" } else { "helpers" };
            format!("{} · {n} {word}", board.depth.label())
        }
    };

    let mut card = v_flex()
        .id(("research-board", index))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("Deep research · {}", board.title))
        .w_full()
        .min_w_0()
        .max_w(t.chat.column_width)
        .sovra_surface(Surface::Matte, cx)
        .border_color(if board.phase == ResearchPhase::Reviewing {
            t.accent.amber.alpha(0.55)
        } else {
            t.material_border_strong
        })
        .p(t.space.medium)
        .gap(t.space.small);

    // 1. Header row with icon badge, title pill, view toggle, and Done collapse toggle.
    let key_view_plan = key.clone();
    let key_view_board = key.clone();
    let key_collapse = key.clone();
    let mut header = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .child(
            h_flex()
                .size(t.layout.compact_control_height)
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(t.radius.small)
                .bg(accent.alpha(0.14))
                .child(Icon::new(IconName::Search).small().text_color(accent)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(t.space.hair)
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.compact)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child("Deep research"),
                        )
                        .child(meta_pill(team_badge, theme.primary, cx)),
                )
                .child(
                    div()
                        .id(("research-board-title", index))
                        .test_support()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .text_color(t.text_secondary)
                        .child(design::paragraph(board.title.clone())),
                ),
        );

    if !board.goals.is_empty() && !collapsed {
        let board_for_plan = board.clone();
        let board_for_kanban = board.clone();
        header = header.child(
            h_flex()
                .flex_shrink_0()
                .gap(t.space.hair)
                .p(t.space.hair)
                .rounded(t.radius.button)
                .bg(t.subtle)
                .border_1()
                .border_color(t.material_border)
                .child(
                    design::button(("research-view-plan", index), "Plan", cx)
                        .xsmall()
                        .selected(!board_view)
                        .accessibility_label("Show research plan view")
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            let ui = shell
                                .chat
                                .research_ui
                                .entry(key_view_plan.clone())
                                .or_insert_with(|| ResearchUiState::from_board(&board_for_plan));
                            ui.board_view = false;
                            shell.chat.remeasure_cards(message);
                            shell.refresh_transcript(cx);
                        })),
                )
                .child(
                    design::button(("research-view-board", index), "Board", cx)
                        .xsmall()
                        .selected(board_view)
                        .accessibility_label("Show research kanban board view")
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            let ui = shell
                                .chat
                                .research_ui
                                .entry(key_view_board.clone())
                                .or_insert_with(|| ResearchUiState::from_board(&board_for_kanban));
                            ui.board_view = true;
                            shell.chat.remeasure_cards(message);
                            shell.refresh_transcript(cx);
                        })),
                ),
        );
    }

    if board.finished {
        let board_for_collapse = board.clone();
        header = header.child(
            design::button(
                ("research-collapse", index),
                if collapsed { "Show plan" } else { "Hide plan" },
                cx,
            )
            .xsmall()
            .ghost()
            .icon(chevron(!collapsed))
            .accessibility_label(if collapsed {
                "Show research plan and sources"
            } else {
                "Hide research plan"
            })
            .on_click(cx.listener(move |shell, _, _, cx| {
                let ui = shell
                    .chat
                    .research_ui
                    .entry(key_collapse.clone())
                    .or_insert_with(|| ResearchUiState::from_board(&board_for_collapse));
                ui.finished_collapsed = !ui.finished_collapsed;
                shell.chat.remeasure_cards(message);
                shell.refresh_transcript(cx);
            })),
        );
    }
    card = card.child(header);

    // 2. Modern 4-step Phase Stepper + thin progress bar.
    card = card.child(render_phase_stepper(board, index, cx));

    // 3. Live Web & Evidence Telemetry strip (sites found, pages read, domains, searches, facts).
    let sources = distinct_sources(board);
    let source_page = chat.research_pages.get(&(index, None)).copied();
    card = card.child(render_telemetry_strip(
        board,
        index,
        message,
        &sources,
        source_page.is_some(),
        cx,
    ));

    if let Some(page) = source_page
        && !sources.is_empty()
    {
        card = card.child(source_list(&sources, (index, None), message, page, cx));
    }

    // 4. Live "Viewing now" & recent domain chips.
    if !board.active_sites.is_empty() || !board.distinct_domains().is_empty() {
        card = card.child(render_sites_ribbon(board, index, message, cx));
    }

    if !collapsed {
        // 5. Highlighted Plan Blueprint (default) or 3-lane Board view (toggle).
        if !board.goals.is_empty() {
            if board_view {
                card = card.child(render_kanban_board(board, index, cx));
            } else {
                card = card.child(render_plan_blueprint(board, index, message, chat, &key, cx));
            }
        }

        // 6. Countdown & Action Bar during Plan Review.
        if board.phase == ResearchPhase::Reviewing {
            card = card.child(render_review_bar(
                board,
                index,
                message,
                &key,
                customize_open,
                cx,
            ));
            if customize_open {
                card = card.child(render_customize_drawer(
                    board, index, message, chat, &key, cx,
                ));
            }
        }
    }

    // 7. Live status footer (kept at bottom so chat auto-follow keeps it visible).
    card.child(
        h_flex()
            .id(("research-board-status", index))
            .test_support()
            .role(if board.finished {
                Role::Note
            } else {
                Role::Status
            })
            .aria_label(board.status.clone())
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .pt(t.space.small)
            .border_t_1()
            .border_color(t.material_border)
            .items_center()
            .child(design::status_icon(icon, |i| i.small().text_color(accent)))
            .child(
                design::paragraph(board.status.clone())
                    .flex_1()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary),
            ),
    )
}

fn render_phase_stepper(
    board: &ResearchBoard,
    index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let active_step = match board.phase {
        ResearchPhase::Planning => 0usize,
        ResearchPhase::Reviewing => 1,
        ResearchPhase::Researching => 2,
        ResearchPhase::Writing => 3,
        ResearchPhase::Done => 4,
    };
    let progress = if board.finished {
        1.0_f32
    } else if board.phase == ResearchPhase::Researching && !board.goals.is_empty() {
        let active_total = board.goals.iter().filter(|g| !g.skipped).count().max(1);
        let finished = board
            .goals
            .iter()
            .filter(|g| {
                !g.skipped && matches!(g.state, ResearchGoalState::Done | ResearchGoalState::Failed)
            })
            .count();
        let done_f = f32::from(u16::try_from(finished).unwrap_or(u16::MAX));
        let total_f = f32::from(u16::try_from(active_total).unwrap_or(u16::MAX));
        0.45 + 0.4 * (done_f / total_f)
    } else {
        match board.phase {
            ResearchPhase::Planning => 0.14,
            ResearchPhase::Reviewing => 0.3,
            ResearchPhase::Researching => 0.5,
            ResearchPhase::Writing => 0.88,
            ResearchPhase::Done => 1.0,
        }
    };
    let labels = ["Plan", "Review", "Research", "Report"];
    let steps = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.small)
        .items_center()
        .children(labels.iter().enumerate().map(|(step_idx, label)| {
            let done = step_idx < active_step;
            let current = step_idx == active_step && !board.finished;
            let color = if done {
                theme.success
            } else if current {
                theme.primary
            } else {
                t.text_secondary
            };
            h_flex()
                .gap(t.space.hair)
                .items_center()
                .child(
                    h_flex()
                        .size(t.layout.research_step_badge)
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(t.radius.pill)
                        .bg(if done {
                            theme.success.alpha(0.16)
                        } else if current {
                            theme.primary.alpha(0.16)
                        } else {
                            t.subtle
                        })
                        .border_1()
                        .border_color(if done || current {
                            color.alpha(0.6)
                        } else {
                            t.material_border
                        })
                        .child(if done {
                            Icon::new(IconName::Check)
                                .xsmall()
                                .text_color(color)
                                .into_any_element()
                        } else {
                            div()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(color)
                                .child(format!("{}", step_idx + 1))
                                .into_any_element()
                        }),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(if current || done {
                            theme.foreground
                        } else {
                            t.text_secondary
                        })
                        .child(*label),
                )
        }));
    let track = div()
        .id(("research-progress-track", index))
        .test_support()
        .w_full()
        .h(t.layout.research_progress_height)
        .rounded(t.radius.pill)
        .bg(t.subtle)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(progress.clamp(0.05, 1.0)))
                .rounded(t.radius.pill)
                .bg(if board.phase == ResearchPhase::Done {
                    theme.success
                } else if board.phase == ResearchPhase::Reviewing {
                    t.accent.amber
                } else {
                    theme.primary
                }),
        );
    v_flex()
        .w_full()
        .gap(t.space.compact)
        .child(steps)
        .child(track)
}

fn render_telemetry_strip(
    board: &ResearchBoard,
    index: usize,
    message: usize,
    sources: &[&ResearchSource],
    sources_open: bool,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let sites = board_sites_count(board);
    let pages_read = board_pages_read_count(board);
    let domains = board_domains_count(board);
    let mut strip = h_flex()
        .id(("research-telemetry", index))
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.compact);

    if sources.is_empty() {
        strip = strip.child(
            div()
                .id(("research-no-sources", index))
                .test_support()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(if board.finished {
                    "No web sources recorded"
                } else if board.phase == ResearchPhase::Reviewing {
                    "Ready to search once you start"
                } else {
                    "No web sources yet"
                }),
        );
    } else {
        let label = source_count(sites.max(sources.len()));
        strip = strip.child(
            disclosure(
                design::button(("research-sources", index), label.clone(), cx)
                    .xsmall()
                    .icon(Icon::new(IconName::Globe).xsmall()),
                (index, None),
                message,
                sources_open,
                &label,
                cx,
            )
            .icon(chevron(sources_open)),
        );
    }

    if pages_read > 0 {
        strip = strip.child(stat_chip(
            format!("{pages_read} read"),
            IconName::BookOpen,
            theme.success,
            cx,
        ));
    }
    if domains > 0 {
        let unit = if domains == 1 { "site" } else { "sites" };
        strip = strip.child(stat_chip(
            format!("{domains} {unit}"),
            IconName::Layers,
            theme.primary,
            cx,
        ));
    }
    if board.searches_run > 0 {
        let unit = if board.searches_run == 1 {
            "search"
        } else {
            "searches"
        };
        strip = strip.child(stat_chip(
            format!("{} {unit}", board.searches_run),
            IconName::Search,
            t.text_secondary,
            cx,
        ));
    }
    if board.facts_count > 0 {
        let unit = if board.facts_count == 1 {
            "fact"
        } else {
            "facts"
        };
        strip = strip.child(stat_chip(
            format!("{} {unit} noted", board.facts_count),
            IconName::Sparkles,
            t.accent.violet,
            cx,
        ));
    }
    strip
}

fn render_sites_ribbon(
    board: &ResearchBoard,
    index: usize,
    message: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let mut ribbon = h_flex()
        .id(("research-sites-ribbon", index))
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.hair);

    for site in board.active_sites.iter().take(4) {
        ribbon = ribbon.child(
            h_flex()
                .gap(t.space.hair)
                .items_center()
                .px(t.space.compact)
                .py(t.space.hair)
                .rounded(t.radius.pill)
                .border_1()
                .border_color(theme.primary.alpha(0.55))
                .bg(theme.primary.alpha(0.1))
                .child(
                    div()
                        .size(t.layout.research_live_dot)
                        .rounded(t.radius.pill)
                        .bg(theme.primary),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(theme.primary)
                        .child(format!("Viewing {site}")),
                ),
        );
    }

    let domains = board.distinct_domains();
    let extra = domains.len().saturating_sub(MAX_SITE_CHIPS);
    for (domain, read) in domains
        .into_iter()
        .filter(|(d, _)| !board.active_sites.contains(d))
        .take(MAX_SITE_CHIPS)
    {
        let dot_color = if read {
            theme.success
        } else {
            t.text_secondary
        };
        ribbon = ribbon.child(
            design::button(
                SharedString::from(format!("research-domain-{index}-{domain}")),
                domain.clone(),
                cx,
            )
            .xsmall()
            .ghost()
            .rounded(t.radius.pill)
            .border_1()
            .border_color(t.material_border)
            .icon(Icon::new(if read {
                IconName::Check
            } else {
                IconName::Globe
            }))
            .accessibility_label(format!(
                "{domain} · {} — show sources",
                if read { "page read" } else { "search result" }
            ))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell
                    .chat
                    .set_research_page(message, (index, None), Some(0));
                shell.refresh_transcript(cx);
            }))
            .text_color(dot_color),
        );
    }
    if extra > 0 {
        ribbon = ribbon.child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(format!("+{extra} more")),
        );
    }
    ribbon
}

fn render_plan_blueprint(
    board: &ResearchBoard,
    index: usize,
    message: usize,
    chat: &ChatPresentation,
    key: &str,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let reviewing = board.phase == ResearchPhase::Reviewing;
    let plan_heading = if reviewing {
        "Highlighted research plan"
    } else {
        "Research plan"
    };
    let mut section = v_flex()
        .id(("research-board-steps", index))
        .test_support()
        .w_full()
        .min_w_0()
        .rounded(t.radius.card)
        .border_1()
        .border_color(if reviewing {
            theme.primary.alpha(0.45)
        } else {
            t.material_border
        })
        .bg(t.subtle)
        .p(t.space.small)
        .gap(t.space.hair)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .justify_between()
                .pb(t.space.compact)
                .child(
                    h_flex()
                        .gap(t.space.compact)
                        .items_center()
                        .child(
                            Icon::new(IconName::ListChecks)
                                .xsmall()
                                .text_color(theme.primary),
                        )
                        .child(
                            div()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(theme.foreground)
                                .child(plan_heading),
                        ),
                )
                .when(reviewing, |row| {
                    row.child(
                        div()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child("Click any step to turn it on or off"),
                    )
                }),
        );

    let ui = chat.research_ui.get(key);
    for (n, goal) in board.goals.iter().enumerate() {
        let page = chat.research_pages.get(&(index, Some(n))).copied();
        let disabled_in_review = ui.is_some_and(|u| u.disabled_goals.contains(&goal.id));
        section = section.child(render_plan_step(
            board,
            goal,
            index,
            message,
            n,
            page,
            key,
            disabled_in_review,
            cx,
        ));
    }
    section
}

#[expect(
    clippy::too_many_arguments,
    reason = "renders one interactive plan step row cleanly"
)]
fn render_plan_step(
    board: &ResearchBoard,
    goal: &ResearchGoal,
    index: usize,
    message: usize,
    n: usize,
    page: Option<usize>,
    key: &str,
    disabled_in_review: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let reviewing = board.phase == ResearchPhase::Reviewing;
    let skipped = goal.skipped || (reviewing && disabled_in_review);
    let open = page.is_some();

    let (state_text, icon, accent) = if skipped {
        ("Skipped", IconName::Minus, t.text_secondary)
    } else if reviewing {
        ("Planned", IconName::Sparkles, theme.primary)
    } else {
        match goal.state {
            ResearchGoalState::Waiting => ("Waiting", IconName::Clock, t.text_secondary),
            ResearchGoalState::Working => {
                if goal.active_site.is_some() {
                    ("Viewing", IconName::Globe, theme.primary)
                } else {
                    ("Working", IconName::Search, theme.primary)
                }
            }
            ResearchGoalState::Done => ("Done", IconName::CircleCheck, theme.success),
            ResearchGoalState::Failed => ("Incomplete", IconName::CircleAlert, theme.danger),
        }
    };
    let sources = goal
        .sources
        .iter()
        .filter(|source| safe_source_url(&source.url))
        .collect::<Vec<_>>();
    let pill_label = if goal.state == ResearchGoalState::Working
        && let Some(site) = &goal.active_site
    {
        format!("Viewing {site}")
    } else if !sources.is_empty() && goal.state == ResearchGoalState::Done {
        format!("{state_text} · {}", source_count(sources.len()))
    } else {
        state_text.to_owned()
    };

    let text = spoken_markdown(&goal.text);
    let show_full = open || reviewing;
    let brief = if !show_full && text.split_whitespace().nth(14).is_some() {
        format!(
            "{}…",
            text.split_whitespace()
                .take(14)
                .collect::<Vec<_>>()
                .join(" ")
        )
    } else {
        text.clone()
    };

    let mut top = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.compact)
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(if skipped { t.text_secondary } else { accent })
                .child(format!("Step {} · {pill_label}", n + 1)),
        );
    if goal.kind == ResearchGoalKind::Deliverable {
        top = top.child(meta_pill("Synthesis".to_owned(), t.accent.violet, cx));
    }
    if let Some(helper) = &goal.helper {
        top = top.child(helper_badge(helper, cx));
    }

    let badge = h_flex()
        .size(t.layout.research_step_badge)
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(t.radius.pill)
        .bg(if skipped {
            t.chrome
        } else if reviewing {
            theme.primary.alpha(0.16)
        } else {
            accent.alpha(0.14)
        })
        .border_1()
        .border_color(if skipped {
            t.material_border
        } else {
            accent.alpha(0.55)
        })
        .child(if reviewing {
            if skipped {
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("—")
                    .into_any_element()
            } else {
                Icon::new(IconName::Check)
                    .xsmall()
                    .text_color(theme.primary)
                    .into_any_element()
            }
        } else if matches!(goal.state, ResearchGoalState::Waiting) {
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(format!("{}", n + 1))
                .into_any_element()
        } else {
            Icon::new(icon)
                .xsmall()
                .text_color(accent)
                .into_any_element()
        });

    let header = v_flex()
        .flex_1()
        .min_w_0()
        .whitespace_normal()
        .gap(t.space.hair)
        .child(top)
        .child(
            design::paragraph(brief)
                .sovra_text(TextRole::Body, cx)
                .text_color(if skipped {
                    t.text_secondary
                } else {
                    theme.foreground
                }),
        );

    let button_id = SharedString::from(format!("research-step-{index}-{n}"));
    let label = format!("Step {} · {pill_label} · {text}", n + 1);
    let button = if reviewing {
        let board_clone = board.clone();
        let key_owned = key.to_owned();
        let goal_id = goal.id.clone();
        design::button(button_id, "", cx)
            .ghost()
            .w_full()
            .h_auto()
            .py(t.space.compact)
            .toggled(!skipped)
            .accessibility_label(if skipped {
                format!("Include {label}")
            } else {
                format!("Skip {label}")
            })
            .child(badge)
            .child(header)
            .on_click(cx.listener(move |shell, _, _, cx| {
                ensure_paused(shell, &board_clone, &key_owned, cx);
                let ui = shell
                    .chat
                    .research_ui
                    .entry(key_owned.clone())
                    .or_insert_with(|| ResearchUiState::from_board(&board_clone));
                if !ui.disabled_goals.remove(&goal_id) {
                    ui.disabled_goals.insert(goal_id.clone());
                }
                shell.chat.remeasure_cards(message);
                shell.refresh_transcript(cx);
            }))
    } else {
        let base = design::button(button_id, "", cx)
            .ghost()
            .w_full()
            .h_auto()
            .py(t.space.compact)
            .child(badge)
            .child(header)
            .child(
                Icon::new(chevron(open))
                    .small()
                    .text_color(t.text_secondary),
            );
        disclosure(base, (index, Some(n)), message, open, &label, cx)
    };

    let mut row = v_flex()
        .w_full()
        .min_w_0()
        .when(n > 0, |el| el.border_t_1().border_color(t.material_border))
        .child(button);

    let note = spoken_markdown(goal.note.trim());
    if !reviewing && (open || (goal.state == ResearchGoalState::Working && !note.is_empty())) {
        let detail = if note.is_empty() {
            match goal.state {
                ResearchGoalState::Waiting => "This step hasn’t started yet.",
                ResearchGoalState::Working => "Waiting for the first update.",
                ResearchGoalState::Done => "No additional notes for this step.",
                ResearchGoalState::Failed => "This step ended before it could finish.",
            }
            .to_owned()
        } else {
            note
        };
        row = row.child(
            div()
                .id(SharedString::from(format!(
                    "research-step-note-{index}-{n}"
                )))
                .test_support()
                .role(Role::Note)
                .aria_label(detail.clone())
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .pl(t.space.small)
                .mb(t.space.compact)
                .border_l_2()
                .border_color(accent)
                .child(design::paragraph(detail)),
        );
    }
    if open && (goal.searches_run > 0 || goal.facts_noted > 0) {
        let mut parts = Vec::new();
        if goal.searches_run > 0 {
            let u = if goal.searches_run == 1 {
                "search"
            } else {
                "searches"
            };
            parts.push(format!("{} {u}", goal.searches_run));
        }
        if goal.facts_noted > 0 {
            let u = if goal.facts_noted == 1 {
                "fact"
            } else {
                "facts"
            };
            parts.push(format!("{} {u} noted", goal.facts_noted));
        }
        row = row.child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .pl(t.space.small)
                .mb(t.space.hair)
                .child(parts.join(" · ")),
        );
    }
    if let Some(page) = page
        && !sources.is_empty()
    {
        row = row.child(source_list(&sources, (index, Some(n)), message, page, cx));
    }
    row
}

fn render_kanban_board(
    board: &ResearchBoard,
    index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let lanes = board.lanes();
    h_flex()
        .id(("research-kanban", index))
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_start()
        .gap(t.space.small)
        .children([
            render_kanban_lane(
                "waiting",
                "Waiting",
                &lanes.waiting,
                t.text_secondary,
                index,
                cx,
            ),
            render_kanban_lane(
                "working",
                "Working",
                &lanes.working,
                theme.primary,
                index,
                cx,
            ),
            render_kanban_lane("done", "Done", &lanes.done, theme.success, index, cx),
        ])
}

fn render_kanban_lane(
    lane_id: &'static str,
    label: &'static str,
    goals: &[&ResearchGoal],
    accent: gpui_kit::Hsla,
    board_index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id(SharedString::from(format!(
            "research-lane-{lane_id}-{board_index}"
        )))
        .test_support()
        .prefer_width(t.layout.kanban_lane_width)
        .gap(t.space.compact)
        .child(
            h_flex()
                .gap(t.space.compact)
                .items_center()
                .child(div().size(t.space.small).rounded(t.radius.pill).bg(accent))
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(format!("{label} · {}", goals.len())),
                ),
        )
        .children(goals.iter().enumerate().map(|(goal_idx, goal)| {
            let mut card = v_flex()
                .id(SharedString::from(format!(
                    "research-goal-{lane_id}-{board_index}-{goal_idx}"
                )))
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .px(t.space.small)
                .py(t.space.compact)
                .rounded(t.radius.small)
                .border_1()
                .border_color(t.material_border)
                .bg(t.subtle);
            if let Some(helper) = &goal.helper {
                card = card.child(helper_badge(helper, cx));
            }
            card = card.child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .min_w_0()
                    .whitespace_normal()
                    .child(design::paragraph(spoken_markdown(&goal.text))),
            );
            if let Some(site) = &goal.active_site {
                card = card.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(accent)
                        .child(format!("Viewing {site}…")),
                );
            } else if !goal.sources.is_empty() {
                card = card.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(source_count(goal.sources.len())),
                );
            }
            card
        }))
}

fn render_review_bar(
    board: &ResearchBoard,
    index: usize,
    message: usize,
    key: &str,
    customize_open: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let countdown = board.countdown.as_ref();
    let paused = countdown.is_none_or(|c| c.paused);
    let remaining = countdown.map_or(0, |c| c.remaining_secs);
    let total = countdown.map_or(10, |c| c.total_secs.max(1));
    let fraction = if paused {
        1.0
    } else {
        (f32::from(remaining) / f32::from(total)).clamp(0.0, 1.0)
    };
    let status_text = if paused {
        "Paused — adjust options below or press Start".to_owned()
    } else {
        format!("Starting automatically in {remaining}s…")
    };

    let board_start = board.clone();
    let key_start = key.to_owned();
    let board_pause = board.clone();
    let key_pause = key.to_owned();
    let board_cust = board.clone();
    let key_cust = key.to_owned();
    let run_cancel = board.run_id.clone();

    let mut bar = v_flex()
        .id(("research-review-bar", index))
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .p(t.space.small)
        .rounded(t.radius.card)
        .border_1()
        .border_color(t.accent.amber.alpha(0.4))
        .bg(t.accent.amber.alpha(0.08));

    if !cx.reduce_motion() && !paused {
        bar = bar.child(
            div()
                .w_full()
                .h(t.layout.research_progress_height)
                .rounded(t.radius.pill)
                .bg(t.subtle)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded(t.radius.pill)
                        .bg(t.accent.amber),
                ),
        );
    }

    let mut actions = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.compact)
        .child(
            design::primary_button(
                ("research-start-now", index),
                if paused {
                    "Start research"
                } else {
                    "Start now"
                },
                cx,
            )
            .small()
            .icon(Icon::new(IconName::Play))
            .accessibility_label("Start research now")
            .on_click(cx.listener(move |shell, _, _, cx| {
                let config = shell.chat.research_ui.get(&key_start).map_or_else(
                    || ResearchUiState::from_board(&board_start).launch_config(&board_start, cx),
                    |ui| ui.launch_config(&board_start, cx),
                );
                send_research(
                    ResearchCommand::StartNow {
                        session_id: shell.state.session_id.clone(),
                        run_id: board_start.run_id.clone(),
                        config,
                    },
                    cx,
                );
            })),
        );

    if !paused {
        actions = actions.child(
            design::button(("research-pause", index), "Pause", cx)
                .small()
                .icon(Icon::new(IconName::Pause))
                .accessibility_label("Pause countdown timer")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    ensure_paused(shell, &board_pause, &key_pause, cx);
                    shell.refresh_transcript(cx);
                })),
        );
    }

    actions = actions
        .child(
            design::button(("research-customize", index), "Customize", cx)
                .small()
                .toggled(customize_open)
                .icon(chevron(customize_open))
                .accessibility_label("Customize team size, helpers, and report length")
                .on_click(cx.listener(move |shell, _, window, cx| {
                    ensure_paused(shell, &board_cust, &key_cust, cx);
                    let ui = shell
                        .chat
                        .research_ui
                        .entry(key_cust.clone())
                        .or_insert_with(|| ResearchUiState::from_board(&board_cust));
                    ui.customize_open = !ui.customize_open;
                    if ui.customize_open {
                        ui.ensure_input(&board_cust, window, cx);
                    }
                    shell.chat.remeasure_cards(message);
                    shell.refresh_transcript(cx);
                })),
        )
        .child(
            design::button(("research-cancel", index), "Cancel", cx)
                .small()
                .ghost()
                .accessibility_label("Cancel research before starting")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    send_research(
                        ResearchCommand::Cancel {
                            session_id: shell.state.session_id.clone(),
                            run_id: run_cancel.clone(),
                        },
                        cx,
                    );
                })),
        );

    bar.child(
        div()
            .id(("research-countdown-status", index))
            .test_support()
            .sovra_text(TextRole::Caption, cx)
            .text_color(t.text_secondary)
            .child(status_text),
    )
    .child(actions)
}

fn render_customize_drawer(
    board: &ResearchBoard,
    index: usize,
    message: usize,
    chat: &ChatPresentation,
    key: &str,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let fallback = ResearchUiState::from_board(board);
    let ui = chat.research_ui.get(key).unwrap_or(&fallback);
    let angles: Vec<&ResearchHelperBadge> = board
        .available_helpers
        .iter()
        .filter(|h| h.origin == ResearchHelperOrigin::ResearchAngle)
        .collect();
    let team_helpers: Vec<&ResearchHelperBadge> = board
        .available_helpers
        .iter()
        .filter(|h| h.origin == ResearchHelperOrigin::TeamHelper)
        .collect();

    let mut drawer = v_flex()
        .id(("research-customize-drawer", index))
        .test_support()
        .w_full()
        .min_w_0()
        .p(t.space.small)
        .gap(t.space.small)
        .sovra_surface(Surface::Subtle, cx);

    // Report length
    let depth_buttons = ResearchDepth::ALL.into_iter().map(|depth| {
        let board_clone = board.clone();
        let key_owned = key.to_owned();
        design::button(
            SharedString::from(format!("research-depth-{index}-{}", depth.label())),
            depth.label(),
            cx,
        )
        .xsmall()
        .selected(ui.depth == depth)
        .on_click(cx.listener(move |shell, _, _, cx| {
            ensure_paused(shell, &board_clone, &key_owned, cx);
            let state = shell
                .chat
                .research_ui
                .entry(key_owned.clone())
                .or_insert_with(|| ResearchUiState::from_board(&board_clone));
            state.depth = depth;
            shell.chat.remeasure_cards(message);
            shell.refresh_transcript(cx);
        }))
    });
    drawer = drawer.child(
        v_flex()
            .gap(t.space.hair)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .child("Report length"),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .children(depth_buttons),
            )
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(ui.depth.summary()),
            ),
    );

    // Team size
    let size_buttons = ResearchTeamSize::PRESETS.into_iter().map(|preset| {
        let board_clone = board.clone();
        let key_owned = key.to_owned();
        design::button(
            SharedString::from(format!("research-size-{index}-{}", preset.short_label())),
            preset.short_label(),
            cx,
        )
        .xsmall()
        .selected(ui.team_size == preset)
        .on_click(cx.listener(move |shell, _, _, cx| {
            ensure_paused(shell, &board_clone, &key_owned, cx);
            let state = shell
                .chat
                .research_ui
                .entry(key_owned.clone())
                .or_insert_with(|| ResearchUiState::from_board(&board_clone));
            state.team_size = preset;
            shell.chat.remeasure_cards(message);
            shell.refresh_transcript(cx);
        }))
    });
    drawer = drawer.child(
        v_flex()
            .gap(t.space.hair)
            .child(div().sovra_text(TextRole::Caption, cx).child("Team size"))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .children(size_buttons),
            )
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(ui.team_size.summary_hint()),
            ),
    );

    // Helpers & angles
    let board_auto = board.clone();
    let key_auto = key.to_owned();
    let board_pick = board.clone();
    let key_pick = key.to_owned();
    let mut helper_section = v_flex()
        .gap(t.space.compact)
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .child("Helpers & angles"),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .child(
                    design::button(("research-helper-auto", index), "Auto-match", cx)
                        .xsmall()
                        .selected(ui.helper_mode == ResearchHelperMode::Auto)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            ensure_paused(shell, &board_auto, &key_auto, cx);
                            let state = shell
                                .chat
                                .research_ui
                                .entry(key_auto.clone())
                                .or_insert_with(|| ResearchUiState::from_board(&board_auto));
                            state.helper_mode = ResearchHelperMode::Auto;
                            shell.chat.remeasure_cards(message);
                            shell.refresh_transcript(cx);
                        })),
                )
                .child(
                    design::button(("research-helper-pick", index), "Choose helpers", cx)
                        .xsmall()
                        .selected(ui.helper_mode == ResearchHelperMode::Selected)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            ensure_paused(shell, &board_pick, &key_pick, cx);
                            let state = shell
                                .chat
                                .research_ui
                                .entry(key_pick.clone())
                                .or_insert_with(|| ResearchUiState::from_board(&board_pick));
                            state.helper_mode = ResearchHelperMode::Selected;
                            shell.chat.remeasure_cards(message);
                            shell.refresh_transcript(cx);
                        })),
                ),
        );

    if ui.helper_mode == ResearchHelperMode::Selected {
        if !angles.is_empty() {
            helper_section = helper_section.child(helper_chip_group(
                "Research angles",
                &angles,
                &ui.selected_helpers,
                board,
                index,
                message,
                key,
                cx,
            ));
        }
        if !team_helpers.is_empty() {
            helper_section = helper_section.child(helper_chip_group(
                "Your team",
                &team_helpers,
                &ui.selected_helpers,
                board,
                index,
                message,
                key,
                cx,
            ));
        }
    }
    drawer = drawer.child(helper_section);

    // Focus note + Update plan button
    let board_regen = board.clone();
    let key_regen = key.to_owned();
    let mut focus_row = v_flex().gap(t.space.hair).child(
        div()
            .sovra_text(TextRole::Caption, cx)
            .child("Focus note (optional)"),
    );
    if let Some(input) = &ui.focus_input {
        focus_row = focus_row.child(Input::new(input).cleanable(true));
    }
    focus_row = focus_row.child(
        h_flex().flex_wrap().gap(t.space.compact).child(
            design::button(("research-update-plan", index), "Update plan", cx)
                .xsmall()
                .icon(Icon::new(IconName::RefreshCw))
                .accessibility_label("Regenerate the research plan with these options")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let config = shell.chat.research_ui.get(&key_regen).map_or_else(
                        || {
                            ResearchUiState::from_board(&board_regen)
                                .launch_config(&board_regen, cx)
                        },
                        |u| u.launch_config(&board_regen, cx),
                    );
                    send_research(
                        ResearchCommand::RegeneratePlan {
                            session_id: shell.state.session_id.clone(),
                            run_id: board_regen.run_id.clone(),
                            config,
                        },
                        cx,
                    );
                })),
        ),
    );
    drawer = drawer.child(focus_row);

    // Auto-start timer
    let timers: [Option<u8>; 5] = [None, Some(5), Some(10), Some(20), Some(0)];
    drawer = drawer.child(
        v_flex()
            .gap(t.space.hair)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .child("Auto-start timer"),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .children(timers.into_iter().map(|timer| {
                        let board_clone = board.clone();
                        let key_owned = key.to_owned();
                        let label = ResearchPreferences::countdown_label(timer);
                        design::button(
                            SharedString::from(format!("research-timer-{index}-{label}")),
                            label,
                            cx,
                        )
                        .xsmall()
                        .selected(ui.countdown_secs == timer)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            ensure_paused(shell, &board_clone, &key_owned, cx);
                            let state = shell
                                .chat
                                .research_ui
                                .entry(key_owned.clone())
                                .or_insert_with(|| ResearchUiState::from_board(&board_clone));
                            state.countdown_secs = timer;
                            shell.chat.remeasure_cards(message);
                            shell.refresh_transcript(cx);
                        }))
                    })),
            ),
    );

    // Save as default toggle
    let board_save = board.clone();
    let key_save = key.to_owned();
    let save_on = ui.save_as_default;
    drawer.child(
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .child(
                design::button(
                    ("research-save-defaults", index),
                    "Remember as my defaults",
                    cx,
                )
                .xsmall()
                .toggled(save_on)
                .icon(Icon::new(if save_on {
                    IconName::Check
                } else {
                    IconName::Bookmark
                }))
                .accessibility_label("Remember these deep research settings for future runs")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    ensure_paused(shell, &board_save, &key_save, cx);
                    let state = shell
                        .chat
                        .research_ui
                        .entry(key_save.clone())
                        .or_insert_with(|| ResearchUiState::from_board(&board_save));
                    state.save_as_default = !state.save_as_default;
                    shell.refresh_transcript(cx);
                })),
            )
            .when(save_on, |el| {
                el.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(cx.theme().success)
                        .child("Saved when you update or start"),
                )
            }),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "helper chip group shared by Research angles and Your team"
)]
fn helper_chip_group(
    title: &'static str,
    helpers: &[&ResearchHelperBadge],
    selected: &[String],
    board: &ResearchBoard,
    index: usize,
    message: usize,
    key: &str,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .gap(t.space.hair)
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(title),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .children(helpers.iter().map(|helper| {
                    let id = helper.id.clone();
                    let active = selected.contains(&id);
                    let board_clone = board.clone();
                    let key_owned = key.to_owned();
                    design::button(
                        SharedString::from(format!("research-helper-{index}-{id}")),
                        format!("{} {}", helper.icon, helper.name),
                        cx,
                    )
                    .xsmall()
                    .selected(active)
                    .tooltip(helper.role.clone())
                    .accessibility_label(format!("{} · {}", helper.name, helper.role))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        ensure_paused(shell, &board_clone, &key_owned, cx);
                        let state = shell
                            .chat
                            .research_ui
                            .entry(key_owned.clone())
                            .or_insert_with(|| ResearchUiState::from_board(&board_clone));
                        if let Some(pos) = state.selected_helpers.iter().position(|x| x == &id) {
                            state.selected_helpers.remove(pos);
                        } else {
                            state.selected_helpers.push(id.clone());
                        }
                        shell.chat.remeasure_cards(message);
                        shell.refresh_transcript(cx);
                    }))
                })),
        )
}

fn helper_badge(helper: &ResearchHelperBadge, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let accent = match helper.origin {
        ResearchHelperOrigin::ResearchAngle => cx.theme().primary,
        ResearchHelperOrigin::TeamHelper => t.accent.violet,
    };
    h_flex()
        .gap(t.space.hair)
        .items_center()
        .px(t.space.compact)
        .py(t.space.hair)
        .rounded(t.radius.pill)
        .bg(accent.alpha(0.12))
        .border_1()
        .border_color(accent.alpha(0.3))
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(accent)
                .child(format!("{} {}", helper.icon, helper.name)),
        )
}

fn meta_pill(
    text: String,
    accent: gpui_kit::Hsla,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    div()
        .px(t.space.compact)
        .py(t.space.hair)
        .rounded(t.radius.pill)
        .bg(accent.alpha(0.12))
        .sovra_text(TextRole::Caption, cx)
        .text_color(accent)
        .child(text)
}

fn stat_chip(
    text: String,
    icon: IconName,
    accent: gpui_kit::Hsla,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .gap(t.space.hair)
        .items_center()
        .px(t.space.compact)
        .py(t.space.hair)
        .rounded(t.radius.pill)
        .border_1()
        .border_color(t.material_border)
        .bg(t.subtle)
        .child(Icon::new(icon).xsmall().text_color(accent))
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(text),
        )
}

trait DotToken {
    fn research_dot_or_badge_small(&self) -> gpui_kit::Rems;
}

impl DotToken for design::SovraTokens {
    fn research_dot_or_badge_small(&self) -> gpui_kit::Rems {
        self.layout.research_step_badge
    }
}

fn board_sites_count(board: &ResearchBoard) -> usize {
    if board.sites_found > 0 {
        board.sites_found
    } else {
        distinct_sources(board).len()
    }
}

fn board_pages_read_count(board: &ResearchBoard) -> usize {
    if board.pages_read > 0 {
        board.pages_read
    } else {
        distinct_sources(board).iter().filter(|s| s.read).count()
    }
}

fn board_domains_count(board: &ResearchBoard) -> usize {
    if board.domains_count > 0 {
        board.domains_count
    } else {
        board.distinct_domains().len()
    }
}

fn chevron(open: bool) -> IconName {
    if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    }
}

fn disclosure(
    button: Button,
    key: (usize, Option<usize>),
    message: usize,
    open: bool,
    label: &str,
    cx: &Context<Shell>,
) -> Button {
    let action = if open { "Hide" } else { "Show" };
    button
        .toggled(open)
        .accessibility_label(format!("{action} {label}"))
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell
                .chat
                .set_research_page(message, key, (!open).then_some(0));
            shell.refresh_transcript(cx);
        }))
}

fn source_count(count: usize) -> String {
    if count == 1 {
        "1 source".into()
    } else {
        format!("{count} sources")
    }
}

// Keep links in plan order. A page one helper read may also
// have appeared among another helper's search results.
fn distinct_sources(board: &ResearchBoard) -> Vec<&ResearchSource> {
    let mut links: Vec<&ResearchSource> = Vec::new();
    for source in board
        .goals
        .iter()
        .flat_map(|g| &g.sources)
        .filter(|s| safe_source_url(&s.url))
    {
        if let Some(previous) = links.iter_mut().find(|s| s.url == source.url) {
            if source.read {
                *previous = source;
            }
        } else {
            links.push(source);
        }
    }
    links
}

fn source_list(
    sources: &[&ResearchSource],
    key: (usize, Option<usize>),
    message: usize,
    page: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (index, step) = key;
    let suffix = step.map_or_else(|| "all".to_owned(), |n| n.to_string());
    let page = page.min(sources.len().saturating_sub(1) / LINKS_PER_PAGE);
    let first = page * LINKS_PER_PAGE;
    let end = (first + LINKS_PER_PAGE).min(sources.len());
    let mut list = v_flex().w_full().min_w_0().gap(t.space.compact);
    if sources.len() > LINKS_PER_PAGE {
        let pages = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(format!("{}–{end} of {}", first + 1, sources.len())),
            );
        let change = |action: &'static str, label: &'static str, next| {
            design::button(
                SharedString::from(format!("research-{action}-{index}-{suffix}")),
                label,
                cx,
            )
            .small()
            .accessibility_label(format!("{label} · Web sources"))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.chat.set_research_page(message, key, Some(next));
                shell.refresh_transcript(cx);
            }))
        };
        list = list.child(
            pages
                .child(change("back", "Back", page.saturating_sub(1)).disabled(page == 0))
                .child(change("next", "Next", page + 1).disabled(end == sources.len())),
        );
    }
    list.children(
        sources
            .iter()
            .enumerate()
            .take(end)
            .skip(first)
            .map(|(i, source)| {
                source_link(source, format!("research-source-{index}-{suffix}-{i}"), cx)
            }),
    )
}

fn source_link(source: &ResearchSource, id: String, cx: &Context<Shell>) -> Button {
    let t = design::tokens(cx);
    let url = source.url.clone();
    let site = sovra_core::source_domain(&url).unwrap_or_else(|| url.clone());
    let kind = if source.read {
        "Page read"
    } else {
        "Search result"
    };
    let title = if source.title.trim().is_empty() || source.title == url {
        "Open web page"
    } else {
        source.title.as_str()
    };
    design::button(SharedString::from(id), "", cx)
        .ghost()
        .role(Role::Link)
        .w_full()
        .h_auto()
        .py(t.space.compact)
        .accessibility_label(format!("Open {title} in browser · {kind} · {url}"))
        .tooltip(url.clone())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .text_color(cx.theme().link)
                        .child(design::paragraph(title.to_owned())),
                )
                .child(
                    div()
                        .min_w_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .text_ellipsis()
                        .child(format!("{site} · {kind}")),
                ),
        )
        .child(
            Icon::new(IconName::ExternalLink)
                .small()
                .text_color(cx.theme().link),
        )
        .on_click(move |_, _, cx| cx.open_url(&url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembering_review_options_preserves_always_pause() {
        let mut board = ResearchBoard::planning("Test");
        board.countdown = Some(sovra_core::ResearchCountdown {
            remaining_secs: 0,
            total_secs: 0,
            paused: true,
        });
        assert_eq!(ResearchUiState::from_board(&board).countdown_secs, None);
    }
}
