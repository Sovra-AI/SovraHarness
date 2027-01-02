//! A session that is a coding program's own screen (Claude Code, Codex and the
//! others): the program fills the page where a conversation would be, with one
//! line above it saying where it stands and what it is working on.

use super::*;
use sovra_core::code::engine::engine_name;
use sovra_core::code::terminal_state::{ANSWER_IT_FIRST, TerminalState};

impl CodeView {
    /// Where the session's program stands and its line, as the runtime last told.
    fn program_state(&self, session_id: &str, cx: &App) -> Option<(TerminalState, String)> {
        let shell = self.shell.upgrade()?;
        shell
            .read(cx)
            .state
            .code
            .terminal_states
            .get(session_id)
            .cloned()
    }

    /// Why nothing can be typed into the session's program now: it asked for the person.
    /// The runtime refuses it too, but by then the box would have emptied itself.
    pub(in crate::code_view) fn program_refusal(
        &self,
        session_id: &str,
        cx: &App,
    ) -> Option<String> {
        let asked = Some(TerminalState::Waiting { rang: true });
        (self.program_state(session_id, cx).map(|(state, _)| state) == asked)
            .then(|| ANSWER_IT_FIRST.to_owned())
    }

    /// Starts the session's program again, on the conversation it had.
    fn resume_program(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if crate::remote_control_view::decline_phone_action(
            "Carry on with this program on the computer.",
            cx,
        ) {
            return;
        }
        // What is left of an ended run goes first: opening a terminal that is
        // still there only shows it again.
        if self.screen_of(session_id, AGENT, cx).is_some() {
            self.dispatch(
                CodeCommand::ConsoleClose {
                    session_id: session_id.to_owned(),
                    console: AGENT,
                },
                cx,
            );
        }
        cx.default_global::<ConsolePanes>()
            .given
            .remove(&(session_id.to_owned(), AGENT));
        self.launch_console(session_id, AGENT, Place::Page, cx);
        let focus = self.terminal_focus(session_id, AGENT, Place::Page, cx);
        window.focus(&focus, cx);
    }

    /// The program's screen in its session's pane on the Sessions page, where
    /// several are watched side by side. It takes keys there like any terminal.
    pub(in crate::code_view) fn program_pane(
        &mut self,
        row: &SessionRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mark = pane_mark(row.number, AGENT);
        let screen = self.terminal_screen(&row.id, AGENT, Place::Pane, cx);
        let Some(screen) = screen else {
            return agents::caption(
                "This program is not running. Open the session and press Resume to carry on.",
                cx,
            )
            .id(("code-program-pane-idle", mark))
            .test_support()
            .into_any_element();
        };
        v_flex()
            .id(("code-program-pane", mark))
            .test_support()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_grow(1.)
            .bg(t.code_background)
            .rounded(t.radius.small)
            .border_1()
            .border_color(t.material_border)
            .child(self.terminal_box(&row.id, AGENT, Some(&screen), Place::Pane, mark, cx))
            .into_any_element()
    }

    /// The page of a session whose helper runs in its own screen.
    pub(in crate::code_view) fn program_page(
        &mut self,
        session: &CodeSessionSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = session.id.clone();
        let program = engine_name(session.engine.as_deref());
        let screen = self.terminal_screen(&id, AGENT, Place::Page, cx);
        let told = self.program_state(&id, cx);
        let running = told.as_ref().is_some_and(|(state, _)| state.runs())
            && screen.as_ref().is_some_and(|screen| screen.ended.is_none());
        let (stands, line) = match (&told, running) {
            (Some((state, line)), true) => (state.words(), line.clone()),
            (Some((state @ TerminalState::Ended { .. }, _)), false) => {
                (state.words(), String::new())
            }
            (Some(_) | None, false) => ("Not running", String::new()),
            (None, true) => (TerminalState::Starting.words(), String::new()),
        };
        let needs_you = matches!(told, Some((TerminalState::Waiting { .. }, _))) && running;
        let spoken = if line.is_empty() {
            format!("{program}: {stands}")
        } else {
            format!("{program}: {stands}. {line}")
        };
        let (resume_id, end_id) = (id.clone(), id.clone());
        let status = h_flex()
            .id("code-program-status")
            .test_support()
            .role(Role::Status)
            .aria_label(spoken)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            // One line at every size: what it is working on gives way, so the
            // program's screen keeps the room.
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .flex_shrink_0()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .when(needs_you, |words| words.text_color(cx.theme().primary))
                    .child(stands),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(if line.is_empty() {
                        program.to_owned()
                    } else {
                        format!("{program} · {line}")
                    }),
            )
            .children((!running).then(|| {
                design::button("code-program-resume", "Resume", cx)
                    .small()
                    .primary()
                    .accessibility_label(format!("Resume {program} where it left off"))
                    .tooltip("Starts the program again on the conversation it had here.")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.resume_program(&resume_id, window, cx);
                    }))
            }))
            .children(running.then(|| {
                design::button("code-program-end", "End", cx)
                    .small()
                    .ghost()
                    .accessibility_label(format!("End {program}"))
                    .tooltip("Closes the program. Resume carries on where it left off.")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.close_console(&end_id, AGENT, cx);
                    }))
            }));
        let focused = self
            .terminal_focus(&id, AGENT, Place::Page, cx)
            .is_focused(window);
        let body = if screen.is_some() {
            self.terminal_box(&id, AGENT, screen.as_ref(), Place::Page, 0, cx)
        } else {
            v_flex()
                .id("code-program-idle")
                .test_support()
                .w_full()
                .flex_grow(1.)
                .min_w_0()
                .items_center()
                .justify_center()
                .p(t.space.small)
                .child(agents::caption(
                    format!("{program} is not running. Resume carries on where it left off."),
                    cx,
                ))
                .into_any_element()
        };
        v_flex()
            .id("code-program-page")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("{program} · {}", session.title))
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.small)
            .p(t.space.small)
            .child(status)
            .child(
                v_flex()
                    .id("code-console-panel")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .flex_grow(1.)
                    // Until the program has drawn at the size this box has, its
                    // rows may be more than fit.
                    .overflow_hidden()
                    .bg(t.code_background)
                    .rounded(t.radius.small)
                    .border_1()
                    .border_color(if focused {
                        cx.theme().ring
                    } else {
                        t.material_border
                    })
                    .child(body),
            )
            .children(Self::terminal_notes(
                &id,
                AGENT,
                screen.as_ref(),
                Place::Page,
                0,
                cx,
            ))
            .into_any_element()
    }
}
