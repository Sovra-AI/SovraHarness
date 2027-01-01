//! How an answer given on the Cockpit reaches the session: held for a moment
//! and then sent, or done at once where there is nothing to take back. Every
//! control of the card and of the message box goes through here, so the guard of
//! the moment after the screen moved is kept in one place.

use super::*;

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
        let now = crate::notifications_view::now();
        if decision.origin == Origin::Card && !self.cockpit.state.armed(now) {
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

    /// Gives the keyboard to the message box of the session in front, for a
    /// message or for the words the card asked for (`mode`). Nothing is sent
    /// until the person sends what they type there.
    pub(in crate::code_view) fn cockpit_to_box(
        &mut self,
        mode: BoxMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.cockpit_front_session(cx) else {
            return;
        };
        self.cockpit.mode = mode;
        let draft = self.draft(&session, window, cx);
        draft.read(cx).focus_handle(cx).focus(window, cx);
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
        if self.cockpit_front().as_deref() != Some(session_id) {
            return;
        }
        let label = format!(
            "Brought {} into the project",
            self.cockpit_name(session_id, cx)
        );
        self.cockpit_done(session_id, label, Vec::new(), window, cx);
    }

    /// Whether an answer on the card counts now. While it does not, the card is
    /// drawn again the moment it does, so its answers are never left looking
    /// switched off.
    pub(super) fn cockpit_armed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let now = crate::notifications_view::now();
        let from = self.cockpit.state.armed_at;
        if self.cockpit.state.armed(now) {
            self.cockpit.arming = None;
            return true;
        }
        if self
            .cockpit
            .arming
            .as_ref()
            .is_none_or(|(at, _)| *at != from)
        {
            let wait = u64::try_from(from.millis().saturating_sub(now.millis())).unwrap_or(0);
            let wake = cx.spawn_in(window, async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(wait))
                    .await;
                view.update(cx, |_, cx| cx.notify()).ok();
            });
            self.cockpit.arming = Some((from, wake));
        }
        false
    }
}
