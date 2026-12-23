//! An agent Sovra stopped in the middle of its work, after a crash or a quit: the
//! note that says what may already have happened, **Carry on** and **Leave it**,
//! programs the earlier run left going, and **Carry on all** for the agents that
//! stopped between steps.
//!
//! What is offered comes from the board (`sovra_core::code::board`) and the words
//! about each step from `sovra_core::code::unfinished`. Carrying on is the runtime's:
//! it checks what happened first and, when a step may already have happened, asks
//! before every change, except in Auto, which never asks. This file only draws the
//! offer and sends the person's choice.

use super::agents::caption;
use super::*;
use gpui_kit::SharedString;
use sovra_core::code::PermissionMode;
use sovra_core::code::board::AgentBoard;
use sovra_core::code::unfinished::{EarlierProgram, Interrupted, Leftovers, Risk};

/// Said by `/carry-on` when no agent was interrupted.
pub(crate) const NOTHING_INTERRUPTED: &str = "No coding session was interrupted, so there is nothing to carry on. Every session finished, or was stopped by you.";
/// What carrying on promises, beside its button, when a step may already have
/// happened: then every change in the next request asks.
const PROMISE: &str = "Carry on lets it first check what its last steps did. It asks before every change, even ones you allowed before, so nothing is repeated without you.";
/// What carrying on does when no step can have happened unseen: the person's usual
/// permissions apply, so nothing is promised about asking.
const USUAL: &str =
    "Carry on lets it first check what its last steps did, then go on with its request.";

/// What carrying on does in Auto, which never asks, even after an interruption.
const AUTO: &str =
    "Carry on lets it first check what its last steps did, then it carries on without asking.";

/// What the card says beside Carry on: only what the next request will really do.
fn promise(interrupted: &Interrupted, mode: PermissionMode) -> &'static str {
    if mode == PermissionMode::Auto {
        AUTO
    } else if interrupted.risk() == Risk::NothingSeen {
        USUAL
    } else {
        PROMISE
    }
}

/// What `/carry-on` and **Carry on all** do with the interrupted agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CarryOnPlan {
    /// Interrupted agents with nothing unfinished: carried on at once.
    pub(crate) together: Vec<String>,
    /// The others, by title: the person looks at each first.
    pub(crate) to_look_at: Vec<(String, String)>,
}

impl CarryOnPlan {
    /// `None` when no agent is offered Carry on.
    pub(crate) fn from_board(board: &AgentBoard) -> Option<Self> {
        let interrupted = board.interrupted();
        if interrupted.is_empty() {
            return None;
        }
        let together: Vec<String> = board
            .carry_on_together()
            .into_iter()
            .map(|card| card.id.clone())
            .collect();
        let to_look_at = interrupted
            .into_iter()
            .filter(|card| !together.contains(&card.id))
            .map(|card| (card.id.clone(), card.title.clone()))
            .collect();
        Some(Self {
            together,
            to_look_at,
        })
    }

    /// What was done, in a sentence or two.
    pub(crate) fn words(&self) -> String {
        let carried = match self.together.len() {
            0 => None,
            1 => Some("1 session carries on.".to_owned()),
            n => Some(format!("{n} sessions carry on.")),
        };
        let look = match self.to_look_at.as_slice() {
            [] => None,
            [(_, title)] => Some(format!(
                "“{title}” needs a look before it carries on. Read its note, then press Carry on or Leave it."
            )),
            more => Some(format!(
                "{} sessions need a look before they carry on. Read each one's note, then press Carry on or Leave it.",
                more.len()
            )),
        };
        carried
            .into_iter()
            .chain(look)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl CodeView {
    /// The offer under an interrupted agent: in its pane on the Agents page
    /// (`place` "card") and under its open conversation ("open").
    pub(super) fn unfinished_note(
        &self,
        place: &'static str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (interrupted, leftovers, title, mode) = {
            let shell = self.shell.upgrade()?;
            let code = &shell.read(cx).state.code;
            let card = code.board.get(session_id)?;
            let interrupted = card.unfinished.clone().filter(|it| !it.dismissed())?;
            let mode = code
                .sessions
                .iter()
                .find(|session| session.id == session_id)
                .map_or(PermissionMode::Manual, |session| session.mode);
            (
                interrupted,
                card.leftovers.clone(),
                card.title.clone(),
                mode,
            )
        };
        let t = design::tokens(cx);
        let key = format!("{place}-{session_id}");
        let line = interrupted.line();
        let (steps, more) = interrupted.shown_steps();
        let waiting = match &interrupted {
            Interrupted::Known(record) => record.queued.len(),
            Interrupted::Unreadable(_) => 0,
        };
        let mut note = v_flex()
            .id(SharedString::from(format!("code-unfinished-{key}")))
            .test_support()
            .role(Role::Group)
            .aria_label(format!("{title} was interrupted"))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.card)
            .border_1()
            .border_color(cx.theme().warning)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .text_color(cx.theme().warning)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("code-unfinished-line-{key}")))
                            .test_support()
                            .role(Role::Status)
                            .aria_label(line.clone())
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(line),
                    ),
            );
        for (index, step) in steps.iter().enumerate() {
            let said = format!("{}: {}", step.summary, step.how);
            note = note.child(
                v_flex()
                    .id(SharedString::from(format!(
                        "code-unfinished-step-{key}-{index}"
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(said)
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(step.summary.clone()),
                    )
                    .child(caption(step.how, cx)),
            );
        }
        if more > 0 {
            note = note.child(caption(
                format!(
                    "And {more} earlier {}. The conversation shows them all.",
                    if more == 1 { "step" } else { "steps" }
                ),
                cx,
            ));
        }
        if waiting > 0 {
            let words = if waiting == 1 {
                "A message you wrote is still waiting. It goes after Carry on.".to_owned()
            } else {
                format!("{waiting} messages you wrote are still waiting. They go after Carry on.")
            };
            note = note.child(
                caption(words.clone(), cx)
                    .id(SharedString::from(format!("code-unfinished-waiting-{key}")))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(words),
            );
        }
        let programs: Vec<EarlierProgram> = leftovers
            .as_ref()
            .map(|leftovers| leftovers.programs().to_vec())
            .unwrap_or_default();
        let shown_words = match programs.as_slice() {
            [] => leftovers.as_ref().and_then(Leftovers::line),
            [_] => Some(
                "This program from the earlier run is still going. Stopping it also stops the programs it started:"
                    .to_owned(),
            ),
            more => Some(format!(
                "These {} programs from the earlier run are still going. Stopping them also stops the programs they started:",
                more.len()
            )),
        };
        if let Some(words) = shown_words {
            note = note.child(
                caption(words.clone(), cx)
                    .id(SharedString::from(format!(
                        "code-unfinished-leftovers-{key}"
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(words)
                    .text_color(cx.theme().warning),
            );
        }
        // Every program a click would stop is named, each on its own line.
        for (index, program) in programs.iter().enumerate() {
            let said = format!("{} (process {})", program.name, program.pid);
            note = note.child(
                div()
                    .id(SharedString::from(format!(
                        "code-unfinished-program-{key}-{index}"
                    )))
                    .test_support()
                    .role(Role::ListItem)
                    .aria_label(said.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(said),
            );
        }
        note = note.child(caption(promise(&interrupted, mode), cx));
        let mut actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.compact);
        if !programs.is_empty() {
            let one = programs.len() == 1;
            for carry_on in [true, false] {
                let (sid, shown) = (session_id.to_owned(), programs.clone());
                let (id, label, said) = match (carry_on, one) {
                    (true, true) => ("stop", "Stop it and carry on", "then carry on"),
                    (true, false) => ("stop", "Stop them and carry on", "then carry on"),
                    (false, true) => ("stop-only", "Stop it", "without carrying on"),
                    (false, false) => ("stop-only", "Stop them", "without carrying on"),
                };
                let id = format!("code-unfinished-{id}-{key}");
                let button = if carry_on {
                    design::primary_button(id, label, cx)
                } else {
                    design::button(id, label, cx)
                };
                actions = actions.child(
                    button
                        .small()
                        .accessibility_label(format!(
                            "Stop what the earlier run of {title} left going, {said}"
                        ))
                        .tooltip(
                            "Sovra checks each one is still the same program before it stops it.",
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.dispatch(
                                CodeCommand::StopLeftovers {
                                    session_id: sid.clone(),
                                    programs: shown.clone(),
                                    carry_on,
                                },
                                cx,
                            );
                        })),
                );
            }
        }
        let carry_id = format!("code-unfinished-carry-on-{key}");
        let carry = if programs.is_empty() {
            design::primary_button(carry_id, "Carry on", cx)
        } else {
            design::button(carry_id, "Carry on", cx)
        };
        let sid = session_id.to_owned();
        actions = actions.child(
            carry
                .small()
                .icon(IconName::Play)
                .accessibility_label(format!("Carry on with {title}"))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.dispatch(
                        CodeCommand::CarryOn {
                            session_id: sid.clone(),
                        },
                        cx,
                    );
                })),
        );
        let sid = session_id.to_owned();
        actions = actions.child(
            design::button(format!("code-unfinished-leave-{key}"), "Leave it", cx)
                .small()
                .ghost()
                .accessibility_label(format!("Leave {title} as it is"))
                .tooltip("Keeps the conversation. The session does nothing until you write to it.")
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.dispatch(
                        CodeCommand::LeaveIt {
                            session_id: sid.clone(),
                        },
                        cx,
                    );
                })),
        );
        Some(note.child(actions).into_any_element())
    }

    /// **Carry on all** at the top of the Agents page, once more than one agent was
    /// interrupted and at least one of them stopped between steps.
    pub(super) fn carry_on_all(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let plan = {
            let shell = self.shell.upgrade()?;
            CarryOnPlan::from_board(&shell.read(cx).state.code.project_board())?
        };
        let all = plan.together.len() + plan.to_look_at.len();
        if plan.together.is_empty() || all < 2 {
            return None;
        }
        let t = design::tokens(cx);
        let together = plan.together.len();
        let left = plan.to_look_at.len();
        let label = if left == 0 {
            format!("Carry on all {together} interrupted sessions")
        } else {
            format!("Carry on the {together} interrupted sessions with no unfinished step")
        };
        let note = (left > 0).then(|| {
            let words = format!(
                "Carries on {together} of {all}. {} a look first: read {} note.",
                if left == 1 {
                    "One needs"
                } else {
                    "The others need"
                },
                if left == 1 { "its" } else { "each one's" },
            );
            caption(words.clone(), cx)
                .id("code-carry-on-all-note")
                .test_support()
                .role(Role::Note)
                .aria_label(words)
        });
        Some(
            v_flex()
                .flex_1()
                .flex_basis(t.layout.card_min_width)
                .min_w_0()
                .items_start()
                .gap(t.space.hair)
                .child(
                    design::button("code-carry-on-all", "Carry on all", cx)
                        .icon(IconName::Play)
                        .accessibility_label(label)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            for session_id in plan.together.clone() {
                                view.dispatch(CodeCommand::CarryOn { session_id }, cx);
                            }
                        })),
                )
                .children(note)
                .into_any_element(),
        )
    }

    /// `/carry-on`: carries on the agents with nothing unfinished and opens what the
    /// person should look at first. The shell has already said so when nothing was
    /// interrupted.
    pub(crate) fn carry_on_from_skill(&mut self, plan: &CarryOnPlan, cx: &mut Context<Self>) {
        // What to look at opens first, so its offer is in front when the others start.
        match (plan.to_look_at.as_slice(), plan.together.as_slice()) {
            ([(id, _)], _) | ([], [id]) => self.open_agent(id, cx),
            _ => self.show_agents(cx),
        }
        for session_id in &plan.together {
            self.dispatch(
                CodeCommand::CarryOn {
                    session_id: session_id.clone(),
                },
                cx,
            );
        }
        self.info = Some(plan.words());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{AUTO, CarryOnPlan, PROMISE, USUAL, promise};
    use sovra_core::code::PermissionMode;
    use sovra_core::code::unfinished::{History, Interrupted, RunId, Unfinished};

    /// Carry on promises every change will ask only when it will: when a step may
    /// already have happened.
    #[test]
    fn carry_on_promises_asking_only_when_a_step_may_have_happened() {
        let record = |history| {
            Unfinished::new(
                "a".repeat(64),
                1,
                "Ship it",
                None,
                history,
                RunId::new(&"b".repeat(64)).expect("a run id"),
            )
        };
        let between = Interrupted::Known(Box::new(record(History::Complete)));
        let damaged = Interrupted::Unreadable("It is damaged.".into());
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Bypass,
        ] {
            assert_eq!(promise(&between, mode), USUAL);
            assert_eq!(promise(&damaged, mode), PROMISE);
        }
        assert!(!USUAL.contains("asks before every change"));
        // Auto never asks, so carrying on promises no asking, whatever happened.
        for interrupted in [&between, &damaged] {
            assert_eq!(promise(interrupted, PermissionMode::Auto), AUTO);
        }
        assert!(!AUTO.contains("asks before"));
    }

    #[test]
    fn the_skill_says_what_it_carried_on_and_what_waits_for_the_person() {
        let plan = |together: &[&str], look: &[&str]| CarryOnPlan {
            together: together.iter().map(|id| (*id).to_owned()).collect(),
            to_look_at: look
                .iter()
                .map(|title| ((*title).to_owned(), (*title).to_owned()))
                .collect(),
        };
        assert_eq!(plan(&["a", "b"], &[]).words(), "2 sessions carry on.");
        assert_eq!(
            plan(&["a"], &["Fix the login page"]).words(),
            "1 session carries on. “Fix the login page” needs a look before it carries on. Read its note, then press Carry on or Leave it."
        );
        // Not every agent left out stopped during a step: one may only have waited
        // for an OK, which did not run. The words are true for each.
        let words = plan(&[], &["x", "y"]).words();
        assert!(
            words.starts_with("2 sessions need a look before they carry on.")
                && !words.contains("middle of a step"),
            "{words}"
        );
    }
}
