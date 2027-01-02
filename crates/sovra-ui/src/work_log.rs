//! The live work log at the top of a reply (AG-UI `ACTIVITY_SNAPSHOT`,
//! `activityType: "sovra.work"`): what Sovra is doing right now, the helpers
//! working side by side, and each step with how long it took. Open while the
//! reply is being worked on, folded to one line once it is done: "Took 11 steps
//! · last: …" on the rail a reply's steps stand on (`design::steps_header`).
//! Work that failed or was stopped keeps its mark and says so without a press.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, h_flex, shimmer::ShimmerText, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    TestSupportExt as _, div,
};
use sovra_core::work::{StepKind, StepState, WorkActivity, WorkHelper, WorkStep, format_duration};

use crate::design::{self, RoundMark, SovraStyled as _, Standing, TextRole};
use crate::shell::Shell;

/// Steps shown while the work is live; the newest ones, so the log never jumps.
const LIVE_STEPS: usize = 6;

/// The blocks a reply folds its work into (its reasoning, then its steps) on
/// one rail, which stands at the edge the reply's words start at.
pub(crate) fn on_rail(blocks: Vec<AnyElement>, cx: &App) -> Div {
    let t = design::tokens(cx);
    // The rail takes the room that is left in a row, so it gets a row.
    h_flex().w_full().min_w_0().items_start().child(
        design::rail(
            blocks
                .into_iter()
                .map(|block| div().w_full().min_w_0().child(block)),
            cx,
        )
        .gap(t.space.hair),
    )
}

/// The work log alone on its rail, where no reasoning stands over it.
pub(crate) fn render(
    work: &WorkActivity,
    index: usize,
    chosen: Option<bool>,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let block = block(work, index, chosen, cx).into_any_element();
    on_rail(vec![block], cx)
}

/// "6 steps" or "1 step".
fn counted(count: u64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The work log as one block of a rail: the line it folds to, what did not
/// work, the helpers and the steps.
///
/// `chosen` is the reader's choice for message `index`: it flips the default
/// (open while working, folded when finished), like the reasoning disclosure.
pub(crate) fn block(
    work: &WorkActivity,
    index: usize,
    chosen: Option<bool>,
    cx: &mut Context<Shell>,
) -> design::Piece {
    let t = design::tokens(cx);
    let live = !work.finished;
    // Open while working and folded when done, unless the reader chose: their
    // choice is kept as made, so hiding the steps mid-task keeps them hidden.
    // A step that was not finished is shown: whoever asks again has to know.
    let open = chosen.unwrap_or(live || work.cut_off_steps() > 0);
    let ending = Ending::of(work);
    let total = work.total_steps();
    let steps = counted(u64::from(total), "step", "steps");
    let side_by_side = live && work.helpers.len() > 1;
    let title = match ending {
        None if side_by_side => format!("{} helpers working side by side", work.helpers.len()),
        None => format!("{steps} so far"),
        Some(_) if work.elapsed_ms > 0 => {
            format!("Took {steps} · {}", format_duration(work.elapsed_ms))
        }
        Some(_) => format!("Took {steps}"),
    };
    // Folded, the line says where the work stands: what Sovra does now, or the
    // last thing it did.
    let tail = match (ending, work.steps.last()) {
        (None, _) if side_by_side => Some(format!("{steps} so far · {}", work.status)),
        (None, _) => Some(work.status.clone()),
        (Some(_), Some(last)) => Some(format!("last: {}", last.label)),
        (Some(_), None) => None,
    }
    .map(SharedString::from);
    // The tick is not drawn: a line with no mark is work in which every step
    // worked. What did not work has its mark before the first word.
    let mark = match ending {
        None => Some(design::status_icon(IconName::LoaderCircle, |icon| {
            icon.xsmall().text_color(cx.theme().primary)
        })),
        Some(Ending::AllWorked) => None,
        Some(Ending::SomeFailed | Ending::Stopped) => {
            Some(design::round_mark(RoundMark::Problem, t.layout.badge_size, cx).into_any_element())
        }
    };
    let mut log = v_flex()
        .id(("work-log", index))
        .test_support()
        .aria_label(SharedString::from(format!("Progress: {}", work.status)))
        .w_full()
        .min_w_0();
    if work.steps.is_empty() {
        // Nothing to open: the words alone.
        log = log.child(
            h_flex()
                .min_h(t.cockpit.fold_height)
                .items_center()
                .gap(t.space.small)
                .children(mark)
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child(title),
                ),
        );
    } else {
        let does = if open { "Hide steps" } else { "Show steps" };
        let says = tail.as_ref().map_or_else(
            || format!("{title}. {does}"),
            |tail| format!("{title} · {tail}. {does}"),
        );
        log = log.child(
            design::steps_header(("work-log-toggle", index), open, title, tail, mark, cx)
                .accessibility_label(says)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.chat.work_open.insert(index, !open);
                    shell.chat.remeasure_message(index);
                    shell.refresh_transcript(cx);
                }))
                .map(design::in_sight),
        );
    }
    // What Sovra does now is read while it is open. What did not work, or that
    // it was stopped, is read without a press and is never cut off.
    let status = work.status.clone();
    let said = match ending {
        None if open || work.steps.is_empty() => Some(
            div()
                .truncate()
                .child(ShimmerText::new(status))
                .into_any_element(),
        ),
        None | Some(Ending::AllWorked) => None,
        Some(Ending::SomeFailed | Ending::Stopped) => {
            Some(div().whitespace_normal().child(status).into_any_element())
        }
    };
    log = log.children(said.map(|said| {
        div()
            .id(("work-log-status", index))
            .test_support()
            .w_full()
            .min_w_0()
            .px(t.space.compact)
            .py(t.space.hair)
            .child(said)
    }));
    if !open {
        return log;
    }
    if !work.helpers.is_empty() {
        log = log.child(
            v_flex()
                .id(("work-log-helpers", index))
                .test_support()
                .w_full()
                .min_w_0()
                .children(
                    work.helpers
                        .iter()
                        .enumerate()
                        .map(|(lane, helper)| render_helper(helper, index, lane, cx)),
                ),
        );
    }
    let shown = if live {
        work.steps.len().saturating_sub(LIVE_STEPS)
    } else {
        0
    };
    let earlier = u64::from(work.hidden_steps) + shown as u64;
    let mut list = v_flex()
        .id(("work-log-steps", index))
        .test_support()
        .w_full()
        .min_w_0()
        .px(t.space.compact);
    if earlier > 0 {
        list = list.child(
            div()
                .py(t.space.hair)
                .sovra_text(TextRole::Fine, cx)
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "{} not shown",
                    counted(earlier, "earlier step", "earlier steps")
                )),
        );
    }
    list = list.children(
        work.steps
            .iter()
            .enumerate()
            .skip(shown)
            .map(|(step_index, step)| render_step(step, index, step_index, cx)),
    );
    log.child(list)
}

/// How the work went, for the mark on its first line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    AllWorked,
    SomeFailed,
    Stopped,
}

impl Ending {
    /// `None` while it still goes on. The check is only for work in which every step worked:
    /// it stands above the words of an AI that may say more than it did.
    fn of(work: &WorkActivity) -> Option<Self> {
        work.finished.then(|| {
            if work.stopped {
                Self::Stopped
            } else if work.failed_steps() > 0 {
                Self::SomeFailed
            } else {
                Self::AllWorked
            }
        })
    }
}

fn kind_icon(kind: StepKind) -> IconName {
    match kind {
        StepKind::Search => IconName::Search,
        StepKind::Read => IconName::BookOpen,
        StepKind::Write => IconName::PenLine,
        StepKind::Save => IconName::Bookmark,
        StepKind::Run => IconName::SquareTerminal,
        StepKind::Remember => IconName::Brain,
        StepKind::Message => IconName::MessageSquare,
        StepKind::Plan => IconName::ListChecks,
        StepKind::Ask => IconName::Users,
        StepKind::Other => IconName::Wrench,
    }
}

/// One helper in one line: its state's sign, its name, how it stands, and what
/// it was asked, what it does and how many steps it took. Nothing is cut.
fn render_helper(
    helper: &WorkHelper,
    log: usize,
    lane: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let (state, standing) = match helper.state {
        StepState::Running => ("Working…", Standing::Working),
        StepState::Done => ("Done", Standing::Ready),
        StepState::Failed => ("Couldn't finish", Standing::Stuck),
    };
    // Two lanes for the same helper differ by what each was asked.
    let mut about: Vec<String> = Vec::new();
    about.extend(helper.task.as_ref().map(|task| format!("“{task}”")));
    about.extend(helper.doing.clone());
    if helper.steps > 0 {
        about.push(counted(u64::from(helper.steps), "step", "steps"));
    }
    let word = div()
        .text_color(standing.tone(cx).ink)
        .child(state)
        .into_any_element();
    design::compact_line(
        SharedString::from(format!("work-helper-{log}-{lane}")),
        design::state_mark(standing),
        helper.name.clone(),
        about.join(" · "),
        Some(word),
        cx,
    )
    .aria_label(SharedString::from(format!("{}: {state}", helper.name)))
    .px(design::tokens(cx).space.compact)
}

fn render_step(
    step: &WorkStep,
    log: usize,
    step_index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let trailing = match (step.state, step.duration_ms()) {
        (StepState::Running, _) => "Working…".to_owned(),
        (StepState::Failed, _) if step.was_cut_off() => "Not finished".to_owned(),
        (StepState::Failed, _) => "Didn't work".to_owned(),
        (StepState::Done, Some(ms)) => format_duration(ms),
        (StepState::Done, None) => "Done".to_owned(),
    };
    // What a step was for matters less than that it did not work.
    let (mark, colour) = match step.state {
        StepState::Running => (kind_icon(step.kind), theme.primary),
        StepState::Done => (kind_icon(step.kind), theme.muted_foreground),
        StepState::Failed if step.was_cut_off() => (IconName::CircleAlert, theme.danger),
        StepState::Failed => (IconName::CircleX, theme.danger),
    };
    // The result stands beside what was done, and the line wraps as one.
    let words = format!("{} · {trailing}", step.label);
    let result = HighlightStyle {
        color: Some(match step.state {
            StepState::Failed => theme.danger,
            StepState::Running | StepState::Done => theme.muted_foreground,
        }),
        ..HighlightStyle::default()
    };
    let line = h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(
            h_flex()
                .flex_shrink_0()
                .w(t.layout.badge_size)
                .h(t.layout.badge_size)
                .items_center()
                .justify_center()
                .child(Icon::new(mark).xsmall().text_color(colour)),
        )
        .child(
            div().flex_1().min_w_0().whitespace_normal().child(
                StyledText::new(words.clone())
                    .with_highlights([(step.label.len()..words.len(), result)]),
            ),
        );
    design::step_row(None, line, None, false, cx)
        .id(SharedString::from(format!("work-step-{log}-{step_index}")))
        .test_support()
        .aria_label(SharedString::from(format!("{}: {trailing}", step.label)))
        // The steps of a helper stand under it.
        .when(!step.helper.is_empty(), |row| row.pl(t.space.medium))
}

#[cfg(test)]
mod tests {
    use sovra_core::work::StepCall;

    use super::*;

    #[test]
    fn the_check_is_only_for_work_in_which_every_step_worked() {
        let after = |steps: &[bool], ok: bool| {
            let mut work = WorkActivity::default();
            for (n, worked) in steps.iter().enumerate() {
                let id = format!("c{n}");
                work.start(StepCall {
                    id: &id,
                    helper: "",
                    helper_name: "",
                    tool: "read_web_page",
                    args: &serde_json::Value::Null,
                    asks_helper: None,
                    title: None,
                    at_ms: 0,
                });
                work.finish_step(&id, *worked, 1);
            }
            assert_eq!(Ending::of(&work), None, "it still goes on");
            work.finish(ok, 2);
            Ending::of(&work)
        };
        assert_eq!(after(&[true, true], true), Some(Ending::AllWorked));
        assert_eq!(after(&[true, false], true), Some(Ending::SomeFailed));
        assert_eq!(after(&[true], false), Some(Ending::Stopped));
        assert_eq!(after(&[true, false], false), Some(Ending::Stopped));
    }
}
