//! Deep research in chat. Keep the plan in order as updates arrive so a reader
//! can follow one question all the way from the first search to the report.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::{
    ResearchBoard, ResearchGoal, ResearchGoalState, ResearchPhase, ResearchSource,
    research::safe_source_url,
};

use crate::Shell;
use crate::agui_widgets::spoken_markdown;
use crate::chat_view::ChatPresentation;
use crate::design::{self, SovraStyled as _, Surface, TextRole};

// Keep the steps within reach without a second scroll area inside chat.
const LINKS_PER_PAGE: usize = 4;

pub(crate) fn render(
    board: &ResearchBoard,
    index: usize,
    message: usize,
    chat: &ChatPresentation,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let incomplete = matches!(
        board.status.as_str(),
        "Stopped" | "Research could not finish"
    ) || board
        .goals
        .iter()
        .any(|g| g.state == ResearchGoalState::Failed);
    let (icon, accent) = match board.phase {
        ResearchPhase::Done if incomplete => (IconName::CircleAlert, theme.danger),
        ResearchPhase::Done => (IconName::CircleCheck, theme.success),
        ResearchPhase::Planning | ResearchPhase::Researching | ResearchPhase::Writing => {
            (IconName::LoaderCircle, theme.primary)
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
        .p(t.space.small)
        .gap(t.space.small)
        .child(
            h_flex()
                .min_w_0()
                .gap(t.space.small)
                .items_center()
                .child(
                    Icon::new(IconName::Search)
                        .small()
                        .text_color(theme.primary),
                )
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("Deep research"),
                ),
        )
        .child(
            div()
                .id(("research-board-title", index))
                .test_support()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(board.title.clone())),
        );

    let sources = distinct_sources(board);
    let total = board.goals.len();
    let done = board
        .goals
        .iter()
        .filter(|g| g.state == ResearchGoalState::Done)
        .count();
    let mut summary = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small);
    if total > 0 && !board.status.ends_with("goals finished") {
        let unit = if total == 1 { "step" } else { "steps" };
        summary = summary.child(
            div()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(format!("{done} of {total} {unit} complete")),
        );
    }
    let source_page = chat.research_pages.get(&(index, None)).copied();
    if sources.is_empty() {
        summary = summary.child(
            div()
                .id(("research-no-sources", index))
                .test_support()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(if board.finished {
                    "No web sources recorded"
                } else {
                    "No web sources yet"
                }),
        );
    } else {
        let label = source_count(sources.len());
        summary = summary.child(
            disclosure(
                design::button(("research-sources", index), label.clone(), cx).small(),
                (index, None),
                message,
                source_page.is_some(),
                &label,
                cx,
            )
            .icon(chevron(source_page.is_some())),
        );
    }
    card = card.child(summary);
    if let Some(page) = source_page
        && !sources.is_empty()
    {
        card = card.child(source_list(&sources, (index, None), message, page, cx));
    }
    if !board.goals.is_empty() {
        card = card.child(
            v_flex()
                .id(("research-board-steps", index))
                .test_support()
                .w_full()
                .min_w_0()
                .children(board.goals.iter().enumerate().map(|(n, goal)| {
                    let page = chat.research_pages.get(&(index, Some(n))).copied();
                    step(goal, index, message, n, page, cx)
                })),
        );
    }
    // Chat follows the end of a running reply. Keep the current activity
    // and word count visible even when the plan is taller than the pane.
    card.child(
        h_flex()
            .id(("research-board-status", index))
            .test_support()
            // Paired phones use a live status to indicate ongoing work.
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
                    .sovra_text(TextRole::Body, cx),
            ),
    )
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

fn step(
    goal: &ResearchGoal,
    index: usize,
    message: usize,
    n: usize,
    page: Option<usize>,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let open = page.is_some();
    let t = design::tokens(cx);
    let theme = cx.theme();
    let (state, icon, accent) = match goal.state {
        ResearchGoalState::Waiting => ("Waiting", IconName::Clock, t.text_secondary),
        ResearchGoalState::Working => ("Working", IconName::Search, theme.primary),
        ResearchGoalState::Done => ("Done", IconName::CircleCheck, theme.success),
        ResearchGoalState::Failed => ("Incomplete", IconName::CircleAlert, theme.danger),
    };
    let sources = goal
        .sources
        .iter()
        .filter(|source| safe_source_url(&source.url))
        .collect::<Vec<_>>();
    let count = sources.len();
    let caption = if count > 0 {
        format!("Step {} · {state} · {}", n + 1, source_count(count))
    } else {
        format!("Step {} · {state}", n + 1)
    };
    let text = spoken_markdown(&goal.text);
    let label = format!("{caption} · {text}");
    let brief = if !open && text.split_whitespace().nth(12).is_some() {
        format!(
            "{}…",
            text.split_whitespace()
                .take(12)
                .collect::<Vec<_>>()
                .join(" ")
        )
    } else {
        text
    };
    let header = v_flex()
        .flex_1()
        .min_w_0()
        .whitespace_normal()
        .gap(t.space.hair)
        .child(
            div()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(caption),
        )
        .child(design::paragraph(brief).sovra_text(TextRole::Body, cx));
    let button = design::button(
        SharedString::from(format!("research-step-{index}-{n}")),
        "",
        cx,
    )
    .ghost()
    .w_full()
    .h_auto()
    .py(t.space.small)
    .child(Icon::new(icon).small().text_color(accent))
    .child(header)
    .child(
        Icon::new(chevron(open))
            .small()
            .text_color(t.text_secondary),
    );
    let mut row = v_flex()
        .w_full()
        .min_w_0()
        .border_t_1()
        .border_color(t.material_border)
        .child(disclosure(
            button,
            (index, Some(n)),
            message,
            open,
            &label,
            cx,
        ));

    // Show live searches without making the person open every working step.
    let note = spoken_markdown(goal.note.trim());
    if open || (goal.state == ResearchGoalState::Working && !note.is_empty()) {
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
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .pl(t.space.small)
                .mb(t.space.small)
                .border_l_2()
                .border_color(accent)
                .child(design::paragraph(detail)),
        );
    }
    if let Some(page) = page
        && !sources.is_empty()
    {
        row = row.child(source_list(&sources, (index, Some(n)), message, page, cx));
    }
    row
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
                    .sovra_text(TextRole::Body, cx)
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
    // These addresses have already passed safe_source_url. Put the site
    // before the label so even a narrow pane shows where a click goes.
    let site = url
        .split_once("://")
        .and_then(|(_, tail)| tail.split(['/', '?', '#']).next())
        .unwrap_or(&url);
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
                        .sovra_text(TextRole::Body, cx)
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
