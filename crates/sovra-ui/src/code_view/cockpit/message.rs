//! The Cockpit's message box. With a session in front it is that session's own
//! draft, the same one its full conversation and its pane on Sessions hold, so
//! nothing typed is lost by going from one to the other. With nothing in front
//! it is one line that starts a session.
//!
//! Both are the drawing's one glass pill: a chip that says who the words are
//! for, the words, and a round arrow that sends them. Over it stands one quiet
//! row with what the session has not read yet and the drafts left in other
//! boxes.
//!
//! A message is sent at once, by the same path as everywhere in Code. Words the
//! card asked for (what to do instead of a step, an own answer to a question)
//! are a decision: held for a moment like every answer, and put back in the box
//! when it is cancelled.

use super::*;
use crate::code_view::agents::caption;
use crate::code_view::new_agent::Outside;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input as Field;
use sovra_core::code::question::QuestionReply;

/// Said where files would be attached: the Cockpit's box takes words only.
const ATTACH: &str = "Attach files in the full conversation";
/// Why **Send** cannot be pressed with nothing in the box.
const NOTHING_TO_SEND: &str = "Type a message first";
/// The same for **Start**.
const NOTHING_TO_START: &str = "Say what you want done first";
/// The chip for words in the line that starts a session, kept while a session
/// is in front and that line is not on the screen.
const KEPT_FOR_NEW: &str = "Draft kept for a new session";
/// What a session's box says while it is empty everywhere but here
/// (`CodeView::draft`). The box is one and the same on every page, so its
/// words are put back when the Cockpit is left.
const DRAFT_WORDS: &str = "Ask for a change, a fix or an explanation…";
/// The chip of the line that starts a session.
const NEW_SESSION: &str = "New session";
/// How much of the room left in the row over the box goes to who is next, for
/// each part that goes to the kept drafts: all but nothing, so the drafts keep
/// the far end without taking words from the line before them.
const NEXT_GROWS: f32 = 1000.;

/// The line that starts a session while none is in front.
pub(super) struct StartLine {
    pub(super) input: Entity<InputState>,
    /// Enter in the line starts the session.
    _enter: Subscription,
}

/// What the chip in the box says, and what sending it is called.
struct Target {
    kind: design::ChipKind,
    /// The quiet words before the name: "To".
    lead: &'static str,
    /// `#1 checkout-validation`: the session by number and by the name of its
    /// work, or by its program where the work has no name of its own.
    name: String,
    sends: String,
}

/// What the box is for, as its chip says it.
fn target(mode: &BoxMode, front: &Front) -> Target {
    let short = front
        .seat
        .number
        .map_or_else(|| front.name.clone(), |number| format!("#{number}"));
    match mode {
        BoxMode::Message => Target {
            kind: design::ChipKind::To,
            lead: "To",
            name: front.seat.tag(),
            sends: format!("Send to {}", front.name),
        },
        // Words the card asked for are an answer, not a message: the chip is
        // in the colours of a request while so.
        BoxMode::Instead { .. } => Target {
            kind: design::ChipKind::Answer,
            lead: "Instead of this step, for",
            name: short,
            sends: format!("Send what {} should do instead", front.name),
        },
        BoxMode::OwnAnswer { .. } => Target {
            kind: design::ChipKind::Answer,
            lead: "Your answer to",
            name: short,
            sends: format!("Send your answer to {}", front.name),
        },
    }
}

/// What the empty box says: who a message goes to, or what the card asked to
/// be typed. `helper` is the program by name. The drawing goes on with "or
/// @worktree-name to message another session": nothing here sends a message
/// by a name typed after @ (that looks for files), so it is not promised.
fn box_words(mode: &BoxMode, front: &Front, helper: &str) -> String {
    match mode {
        BoxMode::Message => format!("Reply to {}", front.name),
        BoxMode::Instead { .. } => format!("Tell {helper} what to try or what to do instead"),
        BoxMode::OwnAnswer { .. } => format!("Type your own answer for {helper}"),
    }
}

/// Words to press in the row over the box, drawn quiet: the drawing's
/// `.nextup button`. `says` is its accessible name; its words are its child.
fn words_button(id: impl Into<gpui_kit::ElementId>, says: String, cx: &App) -> Button {
    let t = design::tokens(cx);
    design::button(id, "", cx)
        .small()
        .ghost()
        .h(t.cockpit.pill_height)
        .min_h(t.cockpit.pill_height)
        .px(t.space.compact)
        .accessibility_label(says)
}

impl CodeView {
    /// Whether the person has words in one of the Cockpit's boxes: the message
    /// for the session in front, or the line that starts one. A phone and a new
    /// request leave the screen alone while so.
    pub(in crate::code_view) fn cockpit_typing(&self, cx: &App) -> bool {
        match self.cockpit_front() {
            Some(id) => self
                .drafts
                .get(&id)
                .is_some_and(|draft| !draft.input.read(cx).value().trim().is_empty()),
            // The line is on the screen only with nothing in front. Behind a
            // session its words are kept and named by a chip, but nobody is
            // typing them: they must not hold the screen unseen.
            None => self.cockpit_line_words(cx),
        }
    }

    /// Whether the line that starts a session holds words.
    fn cockpit_line_words(&self, cx: &App) -> bool {
        self.cockpit
            .start_line
            .as_ref()
            .is_some_and(|line| !line.input.read(cx).value().trim().is_empty())
    }

    /// Whether that line has the keyboard.
    pub(super) fn cockpit_in_line(&self, window: &Window, cx: &App) -> bool {
        self.cockpit
            .start_line
            .as_ref()
            .is_some_and(|line| line.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Whether one of those boxes has the keyboard: someone about to type is
    /// not to be moved either.
    pub(super) fn cockpit_in_box(&self, window: &Window, cx: &App) -> bool {
        let in_draft = self
            .cockpit_front()
            .and_then(|id| self.drafts.get(&id))
            .is_some_and(|draft| draft.input.read(cx).focus_handle(cx).is_focused(window));
        // A line the Cockpit gave the keyboard to by itself is nobody about
        // to type: they pressed nothing there.
        let in_line = self.cockpit_front().is_none()
            && self.cockpit.line_keyboard == LineKeyboard::Theirs
            && self.cockpit_in_line(window, cx);
        in_draft || in_line
    }

    /// Gives the keyboard to the box of what is in front: the session's own
    /// draft, or the line that starts a session.
    pub(super) fn cockpit_focus_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.cockpit_front_session(cx) {
            let draft = self.draft(&session, window, cx);
            draft.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            // Made here when the calm screen was never drawn, so where the
            // keyboard goes does not depend on what was looked at before.
            let line = self.cockpit_line(window, cx);
            line.read(cx).focus_handle(cx).focus(window, cx);
        }
        // Asked for by the person, unless the caller knows better.
        self.cockpit.line_keyboard = LineKeyboard::Theirs;
    }

    /// The line that starts a session, made the first time it is wanted.
    fn cockpit_line(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(line) = &self.cockpit.start_line {
            return line.input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(readout::COCKPIT_START));
        let enter =
            cx.subscribe_in(
                &input,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => view.cockpit_start(window, cx),
                    InputEvent::Change => {
                        // Typed in: the keyboard is there by the person's own hand
                        // now. Start is pressable only with words, so draw again.
                        view.cockpit.line_keyboard = LineKeyboard::Theirs;
                        cx.notify();
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
        self.cockpit.start_line = Some(StartLine {
            input: input.clone(),
            _enter: enter,
        });
        input
    }

    /// Enter in a session's message box. On the Cockpit the words are what its
    /// box is for just then; everywhere else they are sent as always.
    pub(in crate::code_view) fn enter_in_draft(
        &mut self,
        session_id: &str,
        prompt: String,
        queue: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == Page::Cockpit {
            self.cockpit_send(session_id, prompt, queue, window, cx);
        } else {
            let _ = self.submit_as(session_id, prompt, queue, window, cx);
        }
    }

    /// Sends what the Cockpit's box holds for `session_id`.
    pub(super) fn cockpit_send(
        &mut self,
        session_id: &str,
        prompt: String,
        queue: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let words = prompt.trim().to_owned();
        if words.is_empty() {
            // Enter in an empty box: nothing goes, and that is said.
            self.cockpit.said = Some(format!("{NOTHING_TO_SEND}."));
            cx.notify();
            return;
        }
        // The box is this session's only while it is the one in front.
        let mode = if self.cockpit_front().as_deref() == Some(session_id) {
            self.cockpit.mode.clone()
        } else {
            BoxMode::Message
        };
        let name = self.cockpit_name(session_id, cx);
        let asked = mode.clone();
        let (call_id, commands, label) = match mode {
            BoxMode::Message => {
                // At once, with every rule a message has anywhere in Code. Only
                // words that really went to it count as dealing with it.
                if self.submit_as(session_id, prompt, queue, window, cx) == Submitted::Sent {
                    self.cockpit_feed(
                        Input::Done {
                            session_id: session_id.to_owned(),
                            call_id: None,
                            label: format!("Message sent to {name}"),
                            commands: Vec::new(),
                            origin: Origin::Box,
                        },
                        window,
                        cx,
                    );
                }
                return;
            }
            BoxMode::Instead { call_id } => {
                let commands = self.shell.upgrade().and_then(|shell| {
                    let board = &shell.read(cx).state.code.board;
                    board
                        .get(session_id)
                        .map(|card| rules::instead_commands(card, &call_id, &words))
                });
                let Some(commands) = commands else {
                    // The session left the board under the words. They stay in
                    // the box, which is for a message again, and it is said.
                    self.cockpit.mode = BoxMode::Message;
                    self.cockpit.said = Some(format!(
                        "{name} is no longer here, so nothing was sent. Your words are still in the box."
                    ));
                    cx.notify();
                    return;
                };
                (call_id, commands, format!("What to do instead for {name}"))
            }
            BoxMode::OwnAnswer { call_id } => {
                let command = CodeCommand::AnswerQuestion {
                    session_id: session_id.to_owned(),
                    call_id: call_id.clone(),
                    reply: QuestionReply::Answered(vec![vec![words.clone()]]),
                };
                (call_id, vec![command], format!("Your answer for {name}"))
            }
        };
        self.cockpit.mode = BoxMode::Message;
        // Out of the box while they are held; Cancel puts them back, as the
        // answer they were and not as a message beside the request.
        self.cockpit.held_mode = Some((session_id.to_owned(), asked));
        self.clear_draft(session_id, window, cx);
        self.cockpit_decide(
            Decision {
                session_id: session_id.to_owned(),
                call_id: Some(call_id),
                commands,
                label,
                draft: Some(words),
                origin: Origin::Box,
                stay: false,
            },
            window,
            cx,
        );
    }

    /// The program of `session_id` by name: "Claude", "Codex", "Sovra".
    fn cockpit_helper(&self, session_id: &str, cx: &App) -> String {
        self.shell
            .upgrade()
            .and_then(|shell| {
                let board = &shell.read(cx).state.code.board;
                board.get(session_id).map(|card| card.helper().to_owned())
            })
            .unwrap_or_else(|| "it".to_owned())
    }

    /// Puts back what every session's box says while it is empty on the other
    /// pages. Called when the Cockpit is left: here the box says who a message
    /// goes to, which only this page knows.
    pub(super) fn cockpit_box_words_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for draft in self.drafts.values() {
            if draft.input.read(cx).presentation().placeholder().as_str() != DRAFT_WORDS {
                draft.input.update(cx, |input, cx| {
                    input.set_placeholder(DRAFT_WORDS, window, cx);
                });
            }
        }
    }

    /// The message box of the session in front: one glass pill with the chip
    /// that says who the words are for, the words and the round arrow that
    /// sends them. Over it, one quiet row: what waits to be read and the drafts
    /// left elsewhere, after the line that says who is next where the page
    /// gives it (`next`).
    pub(super) fn cockpit_message(
        &mut self,
        front: &Front,
        seats: &[Seat],
        next: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let session = self.session_summary(&front.id, cx)?;
        let draft = self.draft(&session, window, cx);
        let Target {
            kind,
            lead,
            name,
            sends,
        } = target(&self.cockpit.mode, front);
        let asked = self.cockpit.mode != BoxMode::Message;
        let helper = self.cockpit_helper(&front.id, cx);
        let words = box_words(&self.cockpit.mode, front, &helper);
        // Only when they change: setting them draws the box again.
        if draft.read(cx).presentation().placeholder().as_str() != words.as_str() {
            draft.update(cx, |input, cx| input.set_placeholder(words, window, cx));
        }
        let focused = draft.read(cx).focus_handle(cx).is_focused(window);
        let empty = draft.read(cx).value().trim().is_empty();
        let chip = h_flex()
            .flex_shrink(1.)
            .min_w_0()
            .min_h(t.chat.send_size)
            .items_center()
            .gap(t.space.compact)
            .child(design::message_chip(
                "code-cockpit-target",
                kind,
                Some(lead),
                name,
                cx,
            ))
            .children(asked.then(|| {
                design::round_fill_button(
                    "code-cockpit-target-back",
                    IconName::Close,
                    t.cockpit.dismiss,
                    "Write a message",
                    cx,
                )
                .tooltip("The box is for a message again. What you typed stays. (Esc)")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.cockpit.mode = BoxMode::Message;
                    cx.notify();
                }))
            }));
        let field = h_flex()
            .id("code-cockpit-draft")
            .test_support()
            .flex_1()
            .min_w_0()
            .min_h(t.chat.send_size)
            .items_center()
            .px(t.space.compact)
            .child(
                Textarea::new(&draft)
                    .aria_label(format!("{}{}", readout::COCKPIT_MESSAGE_PREFIX, front.name))
                    // The pill is the box: the words have no edge of their own.
                    .appearance(false)
                    .bordered(false)
                    .w_full(),
            );
        let open = front.id.clone();
        // Files are not added here. The way to where they are stays one press
        // away, as a quiet sign in the pill and not a line under it.
        let attach = design::round_fill_button(
            "code-cockpit-attach",
            IconName::Paperclip,
            t.cockpit.turn_button,
            format!("{ATTACH}: open the full conversation of {}", front.name),
            cx,
        )
        .ghost()
        .tooltip(ATTACH)
        .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&open, cx)));
        let (id, input) = (front.id.clone(), draft.clone());
        let send = design::send_button("code-cockpit-send", !empty, cx)
            // Why it cannot be pressed, where it cannot: an empty box must
            // not look like a button that does nothing.
            .accessibility_label(if empty {
                format!("{sends}, not available: {NOTHING_TO_SEND}")
            } else {
                sends
            })
            .tooltip(if empty {
                NOTHING_TO_SEND
            } else if asked {
                "Send these words as your answer (Enter). You can still cancel for a moment."
            } else {
                "Send this message to the session (Enter)"
            })
            .on_click(cx.listener(move |view, _, window, cx| {
                let prompt = input.read(cx).value().to_string();
                view.cockpit_send(&id, prompt, false, window, cx);
            }));
        let pill = design::message_pill("code-cockpit-box", focused, cx)
            // Long words make the pill taller; the chip and the arrow stay on
            // its last line.
            .items_end()
            .flex_wrap()
            .child(chip)
            .child(
                // The words and the arrow stay together and keep a width to
                // type at: where the pill has no room for that beside the
                // chip, they go under it.
                h_flex()
                    .flex_basis(t.cockpit.seat_min_width)
                    .flex_grow(1.)
                    .flex_shrink(1.)
                    .min_w_0()
                    .items_end()
                    .gap(t.space.small)
                    .child(field)
                    .child(attach)
                    .child(send),
            );
        Some(
            v_flex()
                .id("code-cockpit-message")
                .test_support()
                .role(Role::Group)
                .aria_label(format!("{}{}", readout::COCKPIT_MESSAGE_PREFIX, front.name))
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.small)
                .children(self.cockpit_over_box(Some((front, helper.as_str())), seats, next, cx))
                .child(pill)
                .children(self.goal_choice_panel("cockpit", &front.id, cx))
                .children(self.cockpit_notice(cx))
                .into_any_element(),
        )
    }

    /// Why what was typed in the box did not go (a command that needs the
    /// session open, a model that is not set up), said beside the box it was
    /// typed in. Code's own strip above the page leaves it to this line.
    fn cockpit_notice(&self, cx: &App) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let notice = self.notice.clone()?;
        Some(
            caption(notice.clone(), cx)
                .id("code-cockpit-notice")
                .test_support()
                .role(Role::Alert)
                .aria_label(notice)
                // Under the words of the pill, not under its round corner.
                .px(t.cockpit.inset)
                .text_color(cx.theme().danger)
                .into_any_element(),
        )
    }

    /// The row over the box, as the drawing has it: the messages the session
    /// has not read yet, and at the far end the drafts left in other boxes.
    /// `front` is the session in front and its program by name. `next` is the
    /// line that says who is next, where the page gives it: it leads the row,
    /// as in the drawing. `None` where none of that is true.
    fn cockpit_over_box(
        &self,
        front: Option<(&Front, &str)>,
        seats: &[Seat],
        next: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let waiting = front.and_then(|(front, helper)| {
            let shell = self.shell.upgrade()?;
            let inbox = &shell.read(cx).state.code.inbox;
            rules::waiting_words(inbox.get(&front.id)?, helper)
        });
        let drafts = self.cockpit_kept(seats, front.map(|(front, _)| front.id.as_str()), cx);
        if next.is_none() && waiting.is_none() && drafts.is_empty() {
            return None;
        }
        // What was kept stands at the far end, also where it goes under the
        // rest of the row. Beside who is next it takes only the room of its
        // own words: the line before it is the one that is cut.
        let kept = h_flex()
            .flex_grow(1.)
            .min_w_0()
            .max_w_full()
            .flex_wrap()
            .justify_end()
            .gap_x(t.cockpit.band_pad)
            .children(drafts);
        let waiting = waiting.map(|words| {
            div()
                .id("code-cockpit-waiting")
                .test_support()
                .role(Role::Status)
                .aria_label(words.clone())
                .min_w_0()
                .max_w_full()
                .whitespace_normal()
                .text_color(t.text_secondary)
                .child(words)
        });
        Some(
            h_flex()
                .id("code-cockpit-over-box")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_x(t.cockpit.band_pad)
                .gap_y(t.space.hair)
                .min_h(t.cockpit.pill_height)
                .sovra_text(TextRole::Small, cx)
                .text_color(cx.theme().muted_foreground)
                // Who is next leads the row and takes the room that is left,
                // and never less than a name can be read in: narrower than
                // that, the rest of the row goes under it.
                .children(next.map(|next| {
                    div()
                        .flex_basis(t.cockpit.seat_min_width)
                        .flex_grow(NEXT_GROWS)
                        .flex_shrink(1.)
                        .min_w_0()
                        .child(next)
                }))
                .children(waiting)
                .child(kept)
                .into_any_element(),
        )
    }

    /// "Draft kept for #2 garden": the other sessions of the project whose box
    /// holds words, each a way back to it. With a session in front, the words
    /// in the line that starts a session are named the same way. They are
    /// words to press in the colour of a link, at the far end of the row over
    /// the box.
    fn cockpit_kept(
        &self,
        seats: &[Seat],
        front: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let link = cx.theme().link;
        let words = |words: &str, cx: &App| {
            div()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Small, cx)
                .text_color(link)
                .child(words.to_owned())
        };
        let for_new = (front.is_some() && self.cockpit_line_words(cx)).then(|| {
            words_button(
                "code-cockpit-kept-new-session",
                format!("{KEPT_FOR_NEW}. Show the line that starts one"),
                cx,
            )
            .tooltip("Back to all sessions, with what you typed to start one")
            .child(words(KEPT_FOR_NEW, cx))
            .on_click(cx.listener(|view, _, window, cx| {
                view.cockpit_show(None, window, cx);
                view.cockpit_focus_box(window, cx);
            }))
            .into_any_element()
        });
        let saved: HashMap<String, String> = self
            .shell
            .upgrade()
            .map(|shell| {
                let sessions = &shell.read(cx).state.code.sessions;
                sessions
                    .iter()
                    .map(|session| (session.id.clone(), session.draft.clone()))
                    .collect()
            })
            .unwrap_or_default();
        seats
            .iter()
            .filter(|seat| Some(seat.id.as_str()) != front)
            .filter(|seat| {
                // What is typed now, else what was saved for a box not drawn yet.
                self.drafts.get(&seat.id).map_or_else(
                    || {
                        saved
                            .get(&seat.id)
                            .is_some_and(|draft| !draft.trim().is_empty())
                    },
                    |draft| !draft.input.read(cx).value().trim().is_empty(),
                )
            })
            .map(|seat| {
                let kept = format!("Draft kept for {}", seat.tag());
                let id = seat.id.clone();
                words_button(
                    format!("code-cockpit-kept-{}", seat.id),
                    format!("{kept}. Show that session"),
                    cx,
                )
                .tooltip("Show that session, with what you typed for it")
                .child(words(&kept, cx))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.cockpit_show(Some(id.clone()), window, cx);
                }))
                .into_any_element()
            })
            .chain(for_new)
            .collect()
    }

    /// The line that starts a session, at the foot of the screen with none in
    /// front: the same glass pill as a session's message box, with the chip
    /// **New session** where that one says who the words are for.
    ///
    /// The page calls this and pins what it gives under the calm screen, which
    /// is drawn by `calm.rs`; nothing of that screen is drawn here.
    pub(super) fn cockpit_start_box(
        &mut self,
        seats: &[Seat],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let input = self.cockpit_line(window, cx);
        // Words of a session that did not start go back where they were typed,
        // unless something else has been typed there since.
        if let Some(words) = self.cockpit.start_back.take()
            && input.read(cx).value().trim().is_empty()
        {
            let end = words.len();
            input.update(cx, |input, cx| {
                input.set_value(words, window, cx);
                input.set_selected_range(end..end, cx);
            });
        }
        let empty = input.read(cx).value().trim().is_empty();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let under = |words: String, id: &'static str, role: Role, cx: &App| {
            caption(words.clone(), cx)
                .id(id)
                .test_support()
                .role(role)
                .aria_label(words)
                // Under the words of the pill, not under its round corner.
                .px(t.cockpit.inset)
        };
        let problem = self.cockpit.start_problem.clone().map(|words| {
            under(words, "code-cockpit-start-problem", Role::Alert, cx)
                .text_color(cx.theme().danger)
        });
        let starting = self.cockpit.starting.clone().map(|title| {
            under(
                format!("Starting: {title}"),
                "code-cockpit-starting",
                Role::Status,
                cx,
            )
        });
        let send = design::send_button("code-cockpit-start-send", !empty, cx)
            .accessibility_label(if empty {
                format!("Start a session, not available: {NOTHING_TO_START}")
            } else {
                "Start a session with these words".to_owned()
            })
            .tooltip(if empty {
                NOTHING_TO_START
            } else {
                "Start a session in this project that does this (Enter)"
            })
            .on_click(cx.listener(|view, _, window, cx| {
                view.cockpit_start(window, cx);
            }));
        let pill = design::message_pill("code-cockpit-start-box", focused, cx)
            .flex_wrap()
            .child(
                h_flex()
                    .flex_shrink(1.)
                    .min_w_0()
                    .child(design::message_chip(
                        "code-cockpit-start-chip",
                        design::ChipKind::New,
                        None,
                        NEW_SESSION,
                        cx,
                    )),
            )
            .child(
                // As in a session's box: the line and the arrow stay together
                // and go under the chip where there is no room beside it.
                h_flex()
                    .flex_basis(t.cockpit.seat_min_width)
                    .flex_grow(1.)
                    .flex_shrink(1.)
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div().flex_1().min_w_0().px(t.space.compact).child(
                            Field::new(&input)
                                .id("code-cockpit-start-line")
                                .aria_label(readout::COCKPIT_START)
                                // The pill is the box: the line has no edge
                                // of its own.
                                .appearance(false)
                                .bordered(false)
                                .w_full(),
                        ),
                    )
                    .child(send),
            );
        v_flex()
            .id("code-cockpit-start")
            .test_support()
            .role(Role::Group)
            .aria_label("Start a session")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small)
            .children(self.cockpit_over_box(None, seats, None, cx))
            .child(pill)
            .children(starting)
            .children(problem)
            .children(self.cockpit_notice(cx))
            .into_any_element()
    }

    /// Starts a session from the words in that line. It gets what the New
    /// session form would choose by itself, and the Cockpit stays. When the form
    /// has something to ask first it is opened, with the words in place; when
    /// the form holds a request of its own, both are kept and the reason is said
    /// under the line.
    fn cockpit_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.cockpit_line(window, cx);
        let words = input.read(cx).value().trim().to_owned();
        if words.is_empty() {
            // Enter in an empty line: nothing starts, and that is said.
            self.cockpit.said = Some(format!("{NOTHING_TO_START}."));
            cx.notify();
            return;
        }
        self.cockpit.starting = None;
        self.cockpit.start_problem = None;
        match self.start_from_words(&words, window, cx) {
            Outside::Started(title) => {
                // The words went to the session.
                input.update(cx, |input, cx| input.set_value("", window, cx));
                self.cockpit.said = Some(format!("Starting: {title}"));
                self.cockpit.starting = Some(title);
            }
            // The words are in the form now.
            Outside::Form => input.update(cx, |input, cx| input.set_value("", window, cx)),
            Outside::Kept(why) => {
                self.cockpit.said = Some(why.clone());
                self.cockpit.start_problem = Some(why);
            }
        }
        cx.notify();
    }

    /// A session started from the line did not start, and the form that would
    /// say why holds another request: the reason is said under the line and the
    /// words go back in it.
    pub(in crate::code_view) fn cockpit_start_failed(&mut self, words: String, message: &str) {
        let why = format!("“{words}” could not start: {message}");
        self.cockpit.said = Some(why.clone());
        self.cockpit.start_problem = Some(why);
        self.cockpit.start_back = Some(words);
    }
}

#[cfg(test)]
#[path = "box_frame_tests.rs"]
mod box_frame_tests;
