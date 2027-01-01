//! How an answer given on the Cockpit reaches the session: held for a moment
//! and then sent, or done at once where there is nothing to take back. Every
//! control of the card and of the message box goes through here, so the guard of
//! the moment after the screen moved is kept in one place.

use super::*;

/// Said when a press on the card came in the moment after the screen moved.
pub(super) const TOO_SOON: &str =
    "That press was not taken: the screen had only just changed. Press again.";
/// How often the card's answers are drawn again while they grow solid.
const FADE_STEP: Duration = Duration::from_millis(100);

/// A decision to hold for a moment and then send ([`Input::Decide`]).
pub(in crate::code_view) struct Decision {
    pub(in crate::code_view) session_id: String,
    /// The request it answers, when it answers one.
    pub(in crate::code_view) call_id: Option<String>,
    pub(in crate::code_view) commands: Vec<CodeCommand>,
    /// "Allow once for #1 Claude".
    pub(in crate::code_view) label: String,
    /// Words taken out of the message box for it, to put back on Cancel.
    pub(in crate::code_view) draft: Option<String>,
    pub(in crate::code_view) origin: Origin,
    /// The session stays in front (**Save changes**).
    pub(in crate::code_view) stay: bool,
}

impl CodeView {
    /// Holds a decision for a moment, then sends it: every answer the card gives
    /// goes through here. One made on the card in the moment after the screen
    /// moved is not taken, since it was meant for the session before.
    pub(in crate::code_view) fn cockpit_decide(
        &mut self,
        decision: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if decision.origin == Origin::Card && self.cockpit_too_soon(cx) {
            return;
        }
        let Decision {
            session_id,
            call_id,
            commands,
            label,
            draft,
            origin,
            stay,
        } = decision;
        self.cockpit_feed(
            Input::Decide {
                session_id,
                call_id,
                commands,
                label,
                draft,
                origin,
                stay,
            },
            window,
            cx,
        );
    }

    /// Whether a press on the card came in the moment after the screen moved:
    /// it was meant for the session before and is not taken. Every control of
    /// the card asks here first, so what looks not ready yet is what does
    /// nothing, and the person is told why nothing happened.
    pub(super) fn cockpit_too_soon(&mut self, cx: &mut Context<Self>) -> bool {
        if self.cockpit.state.armed(crate::notifications_view::now()) {
            return false;
        }
        self.cockpit.said = Some(TOO_SOON.to_owned());
        cx.notify();
        true
    }

    /// Something done on the card at once, with nothing to hold: `commands` is
    /// what is still to send.
    pub(super) fn cockpit_done(
        &mut self,
        session_id: &str,
        label: String,
        commands: Vec<CodeCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What was already sent is not guarded again: its own press was.
        if !commands.is_empty() && self.cockpit_too_soon(cx) {
            return;
        }
        self.cockpit_feed(
            Input::Done {
                session_id: session_id.to_owned(),
                call_id: None,
                label,
                commands,
                origin: Origin::Card,
            },
            window,
            cx,
        );
    }

    /// An answer to a question card on the Cockpit: held like every decision
    /// there. `command` is the answer as the conversation would send it.
    pub(in crate::code_view) fn cockpit_answer_question(
        &mut self,
        command: CodeCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let CodeCommand::AnswerQuestion {
            session_id,
            call_id,
            reply,
        } = &command
        else {
            return;
        };
        let name = self.cockpit_name(session_id, cx);
        let label = match reply {
            sovra_core::code::question::QuestionReply::Answered(_) => {
                format!("Your answer for {name}")
            }
            sovra_core::code::question::QuestionReply::Dismissed { .. } => {
                format!("Skip the question of {name}")
            }
        };
        self.cockpit_decide(
            Decision {
                session_id: session_id.clone(),
                call_id: Some(call_id.clone()),
                commands: vec![command],
                label,
                draft: None,
                origin: Origin::Card,
                stay: false,
            },
            window,
            cx,
        );
    }

    /// `#1 Claude`, for a line about this session.
    pub(super) fn cockpit_name(&self, session_id: &str, cx: &App) -> String {
        self.shell
            .upgrade()
            .and_then(|shell| {
                shell
                    .read(cx)
                    .state
                    .code
                    .board
                    .get(session_id)
                    .map(rules::name)
            })
            .unwrap_or_else(|| "this session".to_owned())
    }

    /// Words for the session in front: a message, or what the card asked to be
    /// typed (`mode`). Nothing is sent until the person sends what they type.
    ///
    /// The Cockpit draws no message box of its own yet, and a keyboard moved to
    /// a box that is in no drawn page would leave the person typing into
    /// nothing. Until it has one, these words are written where every such box
    /// already is: the session's full conversation, opened on the step or the
    /// question they are for.
    pub(in crate::code_view) fn cockpit_to_box(
        &mut self,
        mode: BoxMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.cockpit_front() else {
            return;
        };
        if self.cockpit_too_soon(cx) {
            return;
        }
        match mode {
            // With its other choices open, and the box for the words ready.
            BoxMode::Instead { call_id } => {
                self.instead_from_card(&session_id, &call_id, window, cx);
            }
            // The conversation's question card has the box for an own answer.
            BoxMode::OwnAnswer { .. } | BoxMode::Message => self.open_agent(&session_id, cx),
        }
        cx.notify();
    }

    /// The work of a session's own copy went into the project: on the Cockpit
    /// that is the session dealt with, so the next one that waits comes in front.
    pub(super) fn cockpit_brought_in(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.cockpit_seats(session_id, cx) {
            return;
        }
        let label = format!(
            "Brought {} into the project",
            self.cockpit_name(session_id, cx)
        );
        // Bringing in leaves the session finished on the board, which would put
        // it back among what waits a moment later. It is marked as looked at, as
        // **Leave it for now** does. Sent from here and not through the reducer:
        // the person confirmed it themselves, so the moment after the screen
        // moved must not drop it.
        self.dispatch(
            CodeCommand::Seen {
                session_id: session_id.to_owned(),
            },
            cx,
        );
        self.cockpit_feed(
            Input::Done {
                session_id: session_id.to_owned(),
                call_id: None,
                label,
                commands: Vec::new(),
                origin: Origin::Card,
            },
            window,
            cx,
        );
    }

    /// How solid the card's answers are while a press would not count yet, or
    /// `None` once it counts. They grow solid over that moment, in steps; for
    /// someone who asked for less motion they change once, when it is over. The
    /// card is drawn again for each step, so its answers are never left looking
    /// switched off.
    pub(super) fn cockpit_arming(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<f32> {
        let now = crate::notifications_view::now();
        let Some(share) = self.cockpit.state.arming(now) else {
            self.cockpit.arming = None;
            return None;
        };
        let dim = design::tokens(cx).cockpit.unarmed_opacity;
        let still = cx.reduce_motion();
        let left = u64::try_from(
            self.cockpit
                .state
                .armed_at
                .millis()
                .saturating_sub(now.millis()),
        )
        .unwrap_or(0);
        let wait = if still {
            Duration::from_millis(left)
        } else {
            FADE_STEP.min(Duration::from_millis(left))
        };
        let wake = Timestamp(
            now.millis()
                .saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX)),
        );
        // One wake-up at a time: a frame drawn for another reason keeps it.
        if self
            .cockpit
            .arming
            .as_ref()
            .is_none_or(|(at, _)| *at <= now || *at > wake)
        {
            let task = cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(wait).await;
                view.update(cx, |view, cx| {
                    // Gone before the frame it asks for, whose own look at the
                    // time decides whether another is needed.
                    view.cockpit.arming = None;
                    cx.notify();
                })
                .ok();
            });
            self.cockpit.arming = Some((wake, task));
        }
        Some(if still {
            dim
        } else {
            (1. - dim).mul_add(-f32::from(share) / 100., 1.)
        })
    }
}
