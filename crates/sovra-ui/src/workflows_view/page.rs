//! How the Workflows page looks: what a person can say to Sovra, and the
//! workflows they have, each with the one thing there is to press.
//!
//! What a row says and offers is decided in `workflow_panel::words`, so that
//! it is tested without a window.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::NavTab;
use sovra_core::workflow_desk::{DeskCommand, StepGlance, WorkflowRow};
use sovra_core::workflow_runs::WorkflowCommand;
use sovra_core::workflows::{CardKind, Hue};

use super::{SKILL, send};
use crate::design::{self, SovraStyled as _, TextRole};
use crate::shell::{PendingDelete, Shell};
use crate::workflow_panel::WorkflowApps;
use crate::workflow_panel::look::{self, Face, TileSize};
use crate::workflow_panel::pane::running::RESUMED;
use crate::workflow_panel::pane::status::Mark;
use crate::workflow_panel::parts::{self, Tone};
use crate::workflow_panel::rows::{RowDoes, RowSays};
use crate::workflow_panel::words;

const ASKS: &str = "What should Sovra do for you?";
const HOW: &str = "Say it like you would to a friend. Sovra builds it, you press Run.";
/// What the empty field shows.
pub(super) const FOR_EXAMPLE: &str = "Every Monday, tell me which tasks are due";
const SKILL_OFF: &str = "The “Automate a task” skill is switched off, so there is nothing to start here. Turn it on in Skills to describe a task.";
const LOADING: &str = "Looking for your workflows…";
const EMPTY: &str = "What you make stands here, ready to run again.";

/// Something to begin with: its name on the page, and the words it puts into
/// the field, for the person to send or to change first.
struct Example {
    key: &'static str,
    name: &'static str,
    icon: IconName,
    hue: Hue,
    says: &'static str,
}

const EXAMPLES: [Example; 3] = [
    Example {
        key: "check-in",
        name: "Check in on me",
        icon: IconName::MessageCircleQuestionMark,
        hue: Hue::Ask,
        says: "Say hello and ask if I am okay. If I say yes, ask me why and write something \
               kind about my answer. If I say no, ask what would help.",
    },
    Example {
        key: "tasks",
        name: "Tasks due this week",
        icon: IconName::Calendar,
        hue: Hue::App,
        says: "Every Monday at 9:00, find my tasks that are due this week and tell me what they \
               are.",
    },
    Example {
        key: "invoices",
        name: "File my invoices",
        icon: IconName::FolderInput,
        hue: Hue::File,
        says: "Every evening at 18:00, look for a new invoice in my Downloads folder and ask me \
               before you move it into my Invoices folder.",
    },
];

/// Whether `words` are those of an example, as it puts them into the field.
pub(super) fn is_an_example(words: &str) -> bool {
    EXAMPLES.iter().any(|example| example.says == words)
}

/// How much room the page has, for what is laid out by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    /// The smallest window at a large text size.
    Little,
    /// What came of a run stands under a name, not beside it.
    Narrow,
    Whole,
}

impl Room {
    const fn of(rems: u16) -> Self {
        match rems {
            0..24 => Self::Little,
            24..40 => Self::Narrow,
            _ => Self::Whole,
        }
    }
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let b = &t.board;
    let room = Room::of(shell.workflows.room);
    let column = v_flex()
        .id("workflows-column")
        .test_support()
        .relative()
        .w_full()
        .min_w_0()
        .max_w(b.page_width)
        .mx_auto()
        .child(design::room_probe(cx, |shell: &mut Shell| {
            &mut shell.workflows.room
        }))
        .child(hero(shell, room, cx))
        .child(list(shell, room, cx));
    div()
        .id("sovra-workflows-view")
        // A phone reaches what is below the window's edge by scrolling this.
        .role(Role::ScrollView)
        .aria_label("Workflows")
        .test_support()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .bg(b.canvas)
        .px(if room == Room::Whole {
            t.space.large
        } else {
            t.space.medium
        })
        .pb(b.page_top)
        .child(column)
        .map(|page| design::follows_keyboard(&shell.workflows.scroll, page))
}

/// What a person came for: one question, one field, and three ways to begin.
fn hero(shell: &Shell, room: Room, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let b = &t.board;
    // A skill switched off on the Skills page cannot be started from here either.
    let skill_on = shell.skills.find(SKILL).is_some_and(|skill| skill.enabled);
    let title = div()
        .w_full()
        .min_w_0()
        .text_center()
        .whitespace_normal()
        .sovra_text(
            if room == Room::Whole {
                TextRole::Hero
            } else {
                TextRole::PageTitle
            },
            cx,
        )
        .child(
            design::paragraph(ASKS)
                .id("workflows-title")
                .test_support()
                .role(Role::Heading)
                .aria_label(ASKS),
        );
    let how = div()
        .w_full()
        .min_w_0()
        .pt(t.space.small)
        .text_center()
        .whitespace_normal()
        .sovra_text(TextRole::Reading, cx)
        .text_color(t.text_secondary)
        .child(
            design::paragraph(HOW)
                .id("workflows-what")
                .test_support()
                .role(Role::Note)
                .aria_label(HOW),
        );
    v_flex()
        .id("workflows-start")
        .test_support()
        .w_full()
        .min_w_0()
        .items_center()
        .pt(if room == Room::Whole {
            b.page_top
        } else {
            t.space.large
        })
        .pb(t.space.large)
        .child(title)
        .child(how)
        .map(|hero| {
            if skill_on {
                hero.child(field(shell, cx)).child(examples(cx))
            } else {
                hero.child(switched_off(cx))
            }
        })
}

/// The field a workflow is asked for in.
fn field(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let b = &t.board;
    h_flex()
        .id("workflows-say-field")
        .w_full()
        .min_w_0()
        .mt(t.space.large)
        .items_end()
        .gap(t.space.small)
        .p(t.space.small)
        .pl(t.space.medium)
        .rounded(b.hero_radius)
        .bg(b.surface)
        .border_1()
        .border_color(b.hero_edge)
        .shadow(b.hero_shadow.clone())
        .child(
            // No role: a screen reader hears the box in it, once.
            div()
                .id("workflows-say")
                .test_support()
                .aria_label(ASKS)
                .aria_value(shell.workflows.say.read(cx).value())
                .flex_1()
                .min_w_0()
                .py(t.space.compact)
                .sovra_text(TextRole::Reading, cx)
                .child(
                    Textarea::new(&shell.workflows.say)
                        .accessibility_id("workflows-say")
                        .appearance(false)
                        .aria_label(ASKS),
                ),
        )
        .child(
            design::action_button("workflows-send", "", cx)
                .icon(Icon::new(IconName::ArrowUp).size(b.icon))
                .size(b.send)
                .min_h(b.send)
                .p_0()
                .flex_shrink_0()
                .accessibility_label("Build it")
                .tooltip("Build it")
                .on_click(cx.listener(|shell, _, window, cx| shell.say_it(window, cx))),
        )
        .child(design::label_in_sight())
        .into_any_element()
}

fn examples(cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let b = &t.board;
    h_flex()
        .id("workflows-examples")
        .test_support()
        .role(Role::Group)
        .aria_label("Examples")
        .w_full()
        .min_w_0()
        .pt(t.space.medium)
        .flex_wrap()
        .justify_center()
        .gap(t.space.small)
        .children(EXAMPLES.iter().map(|example| {
            design::button(format!("workflows-example-{}", example.key), "", cx)
                .ghost()
                .rounded_full()
                .h_auto()
                .p(t.space.compact)
                .pr(t.space.medium)
                .bg(b.surface)
                .shadow(b.card_shadow.clone())
                .text_color(t.text_secondary)
                .accessibility_label(format!("{}: {}", example.name, example.says))
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            look::tile(&Face::Icon(example.icon), example.hue, TileSize::Small, cx)
                                .rounded_full(),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .text_left()
                                .sovra_text(TextRole::Detail, cx)
                                .child(example.name),
                        ),
                )
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.begin_with(example.says, window, cx);
                }))
                .map(design::in_sight)
        }))
        .into_any_element()
}

/// The skill behind the field is off. A field that sent nothing would look
/// like it worked.
fn switched_off(cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .pt(t.space.large)
        .gap(t.space.medium)
        .child(
            parts::words(
                "workflows-skill-off",
                SKILL_OFF,
                Role::Note,
                TextRole::Body,
                Tone::Quiet,
                cx,
            )
            .max_w(t.layout.reading_width)
            .text_center(),
        )
        .child(
            design::action_button("workflows-open-skills", "Open Skills", cx)
                .accessibility_label("Open Skills to turn on Automate a task")
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.navigate_to_tab(NavTab::Skills, window, cx);
                }))
                .map(design::in_sight),
        )
        .into_any_element()
}

/// The person's workflows, or what stands in for them: looking, none yet, or
/// why they could not be read.
fn list(shell: &Shell, room: Room, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let (desk, page) = (&shell.state.workflow_desk, &shell.workflows);
    let (zone, now) = (shell.state.local_zone_or_utc(), shell.state.now());
    let rows: Vec<AnyElement> = desk
        .workflows
        .iter()
        .enumerate()
        .map(|(at, one)| {
            let building = shell.workflow_pane.read(cx).knows_as_being_built(&one.id);
            let says = RowSays::of(one, &shell.state.workflow_runs, building, &zone, now);
            let apps = shell.workflow_pane.read(cx).apps();
            row(at, one, &says, &apps, room, cx)
        })
        .collect();
    let empty = desk.loaded && rows.is_empty() && page.list_problem.is_none();
    v_flex()
        .id("workflows-list")
        .test_support()
        .role(Role::Group)
        .aria_label("Your workflows")
        .w_full()
        .min_w_0()
        .pt(t.space.medium)
        // Stopping them all stands beside the heading, apart from the button
        // that lets them run again: a second press there would stop them.
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(t.space.small)
                .pb(t.space.small)
                .child(
                    // In a narrow window the button goes under the heading,
                    // before the heading breaks inside a word.
                    parts::heading("workflows-list-title", "Your workflows", cx)
                        .sovra_text(TextRole::Title, cx)
                        .w_auto()
                        .flex_shrink_0(),
                )
                .children(stop_everything(shell, cx)),
        )
        .children(all_of_them(shell, cx))
        .children(page.notice.as_ref().map(|notice| {
            parts::said(
                "workflows-notice",
                notice.clone(),
                Role::Status,
                Tone::Plain,
                cx,
            )
        }))
        .children(
            page.create_problem
                .as_ref()
                .map(|problem| wrong("workflows-new-problem", problem, cx)),
        )
        .map(|list| {
            if let Some(problem) = &page.list_problem {
                list.child(wrong("workflows-list-failed", problem, cx))
                    .child(
                        h_flex().w_full().min_w_0().pt(t.space.small).child(
                            design::calm_button("workflows-list-retry", "Try again", cx)
                                .accessibility_label("Look for your workflows again")
                                .on_click(cx.listener(|shell, _, _, cx| shell.list_workflows(cx)))
                                .map(design::in_sight),
                        ),
                    )
            } else if !desk.loaded {
                list.child(parts::said(
                    "workflows-loading",
                    LOADING,
                    Role::Status,
                    Tone::Quiet,
                    cx,
                ))
            } else if empty {
                list.child(parts::words(
                    "workflows-empty",
                    EMPTY,
                    Role::Note,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                ))
            } else {
                list
            }
        })
        .children(rows)
        .child(
            h_flex().w_full().min_w_0().pt(t.space.medium).child(
                design::quiet_button(
                    "workflows-new",
                    Some(IconName::Plus),
                    "Build one yourself, step by step",
                    None,
                    cx,
                )
                .disabled(page.creating.is_some())
                .on_click(cx.listener(|shell, _, _, cx| shell.create_workflow(cx)))
                .map(design::in_sight),
            ),
        )
        .into_any_element()
}

fn wrong(id: &'static str, problem: &str, cx: &App) -> AnyElement {
    parts::said(id, problem.to_owned(), Role::Alert, Tone::Plain, cx).into_any_element()
}

/// **Stop everything**, only while there is anything that runs or could. It
/// is seldom wanted, so it is no more than words.
fn stop_everything(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let (page, standing) = (&shell.workflows, &shell.state.workflow_runs.standing);
    let could_run =
        standing.in_progress > 0 || shell.state.workflow_desk.workflows.iter().any(|one| one.on);
    if standing.everything_stopped.is_some() || !could_run {
        return None;
    }
    Some(
        design::quiet_button(
            "workflows-stop-everything",
            None,
            if page.asked_of_all {
                "Stopping…"
            } else {
                "Stop everything"
            },
            None,
            cx,
        )
        .disabled(page.asked_of_all)
        .accessibility_label("Stop everything: every run, and no new ones until you say so")
        .tooltip("Stops every run, and starts none until you let them run again")
        .on_click(cx.listener(|shell, _, _, cx| {
            let by = crate::workflow_panel::person_at(shell.workspace(), cx);
            shell.ask_of_all_workflows(WorkflowCommand::StopEverything { by }, cx);
        }))
        .map(design::in_sight)
        .into_any_element(),
    )
}

/// Over the list: that everything is stopped, by whom, with the button that
/// lets workflows run again, and what could not be stopped. The button comes
/// first and stays where it is once it was pressed, so nothing takes its
/// place under the pointer.
fn all_of_them(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let b = &t.board;
    let page = &shell.workflows;
    let stopped = shell
        .state
        .workflow_runs
        .standing
        .everything_stopped
        .as_ref();
    let resumed = page.resumed && stopped.is_none();
    if stopped.is_none() && !resumed && page.stop_problem.is_none() {
        return None;
    }
    let line =
        |id: &'static str, words: String, role: Role| parts::said(id, words, role, Tone::Plain, cx);
    let words = match stopped {
        Some(stopped) => Some(line("workflows-stopped", stopped.words(), Role::Status)),
        None => resumed.then(|| line("workflows-resumed", RESUMED.to_owned(), Role::Status)),
    };
    let stop = stopped.map(|stopped| stopped.stop.clone());
    let again = words.map(|words| {
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.medium)
            .child(
                parts::run_again("workflows-run-again", page.asked_of_all, cx)
                    .disabled(page.asked_of_all || stop.is_none())
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        let Some(stop) = stop.clone() else {
                            return;
                        };
                        shell.let_workflows_run_again(stop, false, cx);
                    }))
                    .map(design::in_sight),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex_basis(t.layout.card_min_width)
                    .child(words),
            )
    });
    Some(
        v_flex()
            .id("workflows-all")
            .test_support()
            .role(Role::Group)
            .aria_label("All workflows")
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .p(t.space.medium)
            .mb(t.space.small)
            .rounded(b.card_radius)
            .bg(b.surface)
            .border_1()
            .border_color(b.line)
            .children(again)
            .children(
                page.stop_problem
                    .clone()
                    .map(|problem| line("workflows-stop-problem", problem, Role::Alert)),
            )
            .children(
                page.unreadable
                    .clone()
                    // Everything was stopped again since: that is another stop.
                    .filter(|stop| stopped.is_some_and(|stopped| stopped.stop == *stop))
                    .map(|stop| {
                        parts::run_without_the_stop("workflows-run-again-anyway", cx)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.let_workflows_run_again(stop.clone(), true, cx);
                            }))
                            .map(design::in_sight)
                    }),
            )
            .into_any_element(),
    )
}

/// The first steps of a workflow as tiles, one over the edge of the other.
fn trail(one: &WorkflowRow, apps: &WorkflowApps, room: Room, cx: &App) -> AnyElement {
    const SHOWN: usize = 3;
    let t = design::tokens(cx);
    let b = &t.board;
    let mut kinds: Vec<(CardKind, Option<String>)> = Vec::new();
    for step in &one.glance {
        let kind = match step {
            StepGlance::Do(action) => CardKind::of_action(action),
            StepGlance::AskMeFirst => CardKind::Ask,
            // A question and its two paths are one card.
            StepGlance::If if matches!(kinds.last(), Some((CardKind::Ask, _))) => continue,
            StepGlance::If => CardKind::Path,
            StepGlance::Wait => CardKind::Wait,
            StepGlance::Stop => CardKind::Stop,
        };
        let app = match step {
            StepGlance::Do(action) => apps.app_of(action),
            _ => None,
        };
        kinds.push((kind, app));
    }
    if kinds.is_empty() {
        kinds.push((CardKind::Unknown, None));
    }
    let shown = if room == Room::Little { 1 } else { SHOWN };
    let group = SharedString::from(format!("workflows-row-{}", one.id));
    h_flex()
        .flex_shrink_0()
        .when(room != Room::Little, |trail| trail.w(b.trail_width))
        .children(
            kinds
                .into_iter()
                .take(shown)
                .enumerate()
                .map(|(at, (kind, app))| {
                    look::tile(
                        &Face::of(kind, app.as_deref()),
                        kind.hue(),
                        TileSize::Card,
                        cx,
                    )
                    .when(at > 0, |tile| {
                        tile.ml(-b.tile_overlap)
                            .shadow(b.edged(b.canvas))
                            .group_hover(group.clone(), |tile| tile.shadow(b.edged(b.surface)))
                    })
                }),
        )
        .into_any_element()
}

/// One workflow: its steps as tiles, its name, when it runs, what came of it
/// last, and one thing to press. The rest of the row opens it.
fn row(
    at: usize,
    one: &WorkflowRow,
    says: &RowSays,
    apps: &WorkflowApps,
    room: Room,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let b = &t.board;
    if let Some(problem) = &one.problem {
        return unreadable(at, one, problem, cx);
    }
    let called = words::visible(&one.shown_as).into_owned();
    let group = SharedString::from(format!("workflows-row-{}", one.id));
    let result = says.result.as_ref().map(|(words, mark)| {
        let ink = match mark {
            Mark::You => b.you,
            Mark::Bad => b.failed,
            Mark::Good | Mark::Busy | Mark::Clock | Mark::Nothing => t.text_secondary,
        };
        h_flex()
            .id(("workflows-row-result", at))
            .test_support()
            .role(Role::Note)
            .aria_label(SharedString::from(words.clone()))
            .min_w_0()
            .items_center()
            .gap(t.space.compact)
            .sovra_text(TextRole::Detail, cx)
            .text_color(ink)
            .children(match mark {
                Mark::Good => Some(
                    Icon::new(IconName::Check)
                        .size(b.icon_small)
                        .text_color(b.done)
                        .into_any_element(),
                ),
                Mark::Busy => Some(design::spinner(
                    Icon::new(IconName::LoaderCircle)
                        .size(b.icon_small)
                        .text_color(b.accent),
                )),
                Mark::Bad => Some(
                    Icon::new(IconName::TriangleAlert)
                        .size(b.icon_small)
                        .text_color(b.failed)
                        .into_any_element(),
                ),
                Mark::You | Mark::Clock | Mark::Nothing => None,
            })
            .child(
                div()
                    .min_w_0()
                    // Under the name it has the whole width, and breaks there.
                    .when(room != Room::Whole, gpui_kit::Styled::flex_1)
                    .whitespace_normal()
                    .text_left()
                    .child(words.clone()),
            )
            .when(room != Room::Whole, |result| result.w_full().items_start())
    });
    let (beside, below) = if room == Room::Whole {
        (result, None)
    } else {
        (None, result)
    };
    let name = v_flex()
        .flex_1()
        .min_w_0()
        .items_start()
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_left()
                .whitespace_normal()
                .sovra_text(TextRole::Item, cx)
                .text_color(cx.theme().foreground)
                .child(called.clone()),
        )
        .child(
            div()
                .id(("workflows-row-when", at))
                .test_support()
                .role(Role::Note)
                .aria_label(SharedString::from(says.when.clone()))
                .w_full()
                .min_w_0()
                .text_left()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .text_color(cx.theme().muted_foreground)
                .child(says.when.clone()),
        )
        .children(below);
    let id = one.id.clone();
    let opens = design::with_soft_corners(design::button(("workflows-row", at), "", cx), cx)
        .ghost()
        .bg(cx.theme().transparent)
        .accessibility_label(format!("{called}. {} Open it", says.whole()))
        .flex_1()
        .h_auto()
        .py(t.space.medium)
        .px(t.space.small)
        .items_center()
        .justify_start()
        .whitespace_normal()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(t.space.medium)
                .child(trail(one, apps, room, cx))
                .child(name)
                .children(beside.map(|result| result.flex_shrink_0().max_w(b.name_least * 2.))),
        )
        .on_click(cx.listener(move |shell, _, _, cx| {
            // What happened last has been read by now.
            shell.workflows.notice = None;
            shell.open_workflow(id.clone(), cx);
        }))
        .map(design::in_sight);
    h_flex()
        .group(group)
        .relative()
        // Its tiles stand under the heading, and what marks it under the
        // pointer reaches a little past them.
        .mx(-t.space.small)
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .pr(t.space.small)
        .rounded(b.card_radius)
        .hover(|row| row.bg(b.surface))
        .when(at > 0, |row| {
            row.child(
                div()
                    .absolute()
                    .top_0()
                    .left(t.space.small)
                    .right(t.space.small)
                    .border_t_1()
                    .border_color(b.line),
            )
        })
        .child(opens)
        .children(control(at, one, &called, says.does, cx))
        .into_any_element()
}

/// The one thing to press at the end of a row.
fn control(
    at: usize,
    one: &WorkflowRow,
    called: &str,
    does: RowDoes,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let b = &t.board;
    let id = one.id.clone();
    match does {
        RowDoes::Nothing => None,
        RowDoes::Answer => Some(
            design::action_button(("workflows-row-answer", at), "Answer", cx)
                .accessibility_label(format!("Answer {called}"))
                .on_click(cx.listener(move |shell, _, _, cx| shell.open_workflow(id.clone(), cx)))
                .map(design::in_sight)
                .into_any_element(),
        ),
        RowDoes::Run(version) => Some(
            design::round_icon_button(("workflows-row-run", at), b.action)
                .ghost()
                .icon(Icon::new(IconName::Play).size(b.icon))
                .flex_shrink_0()
                .bg(b.accent_soft)
                .text_color(b.accent)
                .accessibility_label(format!("Run {called}"))
                .tooltip("Run")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.run_from_the_page(&id, version, cx);
                }))
                .map(design::in_sight)
                .into_any_element(),
        ),
        RowDoes::Switch { on, version } => Some(
            div()
                .flex_shrink_0()
                .px(t.space.compact)
                .child(
                    Switch::new(("workflows-row-on", at))
                        .checked(on)
                        .accessibility_label(if on {
                            format!("{called} starts by itself. Switch that off")
                        } else {
                            format!("{called} does not start by itself now. Switch that on")
                        })
                        .tooltip(if on {
                            "Starts by itself"
                        } else {
                            "Does not start by itself"
                        })
                        .on_click(cx.listener(move |shell, wanted: &bool, _, cx| {
                            shell.switch_from_the_page(&id, version, *wanted, cx);
                        })),
                )
                .map(design::group_in_sight)
                .into_any_element(),
        ),
    }
}

/// A workflow whose file cannot be read says why, and offers the two things
/// that still work.
fn unreadable(at: usize, one: &WorkflowRow, problem: &str, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let called = words::visible(&one.shown_as).into_owned();
    let delete_key = format!("workflow:{}", one.id);
    let armed = PendingDelete::is(cx, &delete_key);
    let (off, gone) = (one.id.clone(), one.clone());
    let deletes = cx.listener(move |shell: &mut Shell, _: &ClickEvent, _, cx| {
        shell.delete_unreadable_workflow(&gone, cx);
    });
    // Asked, **Delete** itself becomes **Keep it**: the same control, so the
    // keyboard stays on it and Enter pressed twice deletes nothing.
    let answers: Vec<AnyElement> = if armed {
        parts::keep_or_delete(
            ("workflows-row-delete", at),
            ("workflows-row-delete-yes", at),
            Some(&called),
            cx.listener(|shell, _, _, cx| {
                shell.forget_pending_delete(cx);
                cx.notify();
            }),
            deletes,
            cx,
        )
        .into()
    } else {
        vec![
            design::calm_button(("workflows-row-delete", at), "Delete", cx)
                .accessibility_label(format!("Delete {called}"))
                .on_click(deletes)
                .map(design::in_sight)
                .into_any_element(),
        ]
    };
    v_flex()
        .id(("workflows-row", at))
        .test_support()
        .role(Role::Group)
        .aria_label(SharedString::from(format!(
            "{called}. {}",
            words::visible(problem)
        )))
        .w_full()
        .min_w_0()
        .py(t.space.medium)
        .gap(t.space.small)
        .when(at > 0, |row| row.border_t_1().border_color(t.board.line))
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Item, cx)
                .child(called.clone()),
        )
        .child(parts::words(
            ("workflows-row-problem", at),
            format!("This workflow cannot be opened. {problem}"),
            Role::Note,
            TextRole::Detail,
            Tone::Quiet,
            cx,
        ))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .children(one.on.then(|| {
                    design::calm_button(("workflows-row-off", at), "Turn off", cx)
                        .accessibility_label(format!("Turn off {called}"))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            let by = crate::workflow_panel::person_at(shell.workspace(), cx);
                            let id = off.clone();
                            send(DeskCommand::TurnOff { id, by }, cx);
                        }))
                        .map(design::in_sight)
                }))
                .children(answers),
        )
        .children(armed.then(|| {
            parts::said(
                ("workflows-row-history", at),
                format!("{} {}", words::what_goes(&called), words::WHAT_STAYS),
                Role::Note,
                Tone::Plain,
                cx,
            )
        }))
        .into_any_element()
}
