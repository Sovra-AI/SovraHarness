//! The Cockpit's message box. With a session in front it is that session's own
//! draft, the same one its full conversation and its pane on Sessions hold, so
//! nothing typed is lost by going from one to the other. With nothing in front
//! it is one line that starts a session.
//!
//! A message is sent at once, by the same path as everywhere in Code. Words the
//! card asked for (what to do instead of a step, an own answer to a question)
//! are a decision: held for a moment like every answer, and put back in the box
//! when it is cancelled.

use super::*;
use crate::code_view::agents::caption;
use crate::code_view::new_agent::Outside;
use gpui_kit::component::button::ButtonVariants;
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

/// The line that starts a session while none is in front.
pub(super) struct StartLine {
    pub(super) input: Entity<InputState>,
    /// Enter in the line starts the session.
    _enter: Subscription,
}

/// What the box is for, as its chip says it, and what sending it is called.
fn target(mode: &BoxMode, front: &Front) -> (String, String) {
    let short = front
        .seat
        .number
        .map_or_else(|| front.name.clone(), |number| format!("#{number}"));
    match mode {
        BoxMode::Message => (
            format!("To {short} {}", front.focus.place.name),
            format!("Send to {}", front.name),
        ),
        BoxMode::Instead { .. } => (
            format!("Instead of this step, for {short}"),
            format!("Send what {} should do instead", front.name),
        ),
        BoxMode::OwnAnswer { .. } => (
            format!("Your answer to {short}"),
            format!("Send your answer to {}", front.name),
        ),
    }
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

    /// The message box of the session in front, with what it is for and what
    /// waits for it.
    pub(super) fn cockpit_message(
        &mut self,
        front: &Front,
        seats: &[Seat],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let session = self.session_summary(&front.id, cx)?;
        let draft = self.draft(&session, window, cx);
        let (chip, sends) = target(&self.cockpit.mode, front);
        let asked = self.cockpit.mode != BoxMode::Message;
        let waiting = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.inbox.get(&front.id).map(Vec::len))
            .unwrap_or_default();
        let note = match (waiting, front.row.running) {
            (0, false) => None,
            (0, true) => Some("It reads a message when its current step ends.".to_owned()),
            (1, _) => Some("1 message is waiting for it.".to_owned()),
            (waiting, _) => Some(format!("{waiting} messages are waiting for it.")),
        };
        let head = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .id("code-cockpit-target")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(chip.clone())
                    .min_w_0()
                    .max_w_full()
                    .truncate()
                    .px(t.space.small)
                    .rounded(t.radius.pill)
                    .bg(t.subtle)
                    .sovra_text(TextRole::Caption, cx)
                    // Words the card asked for are an answer, not a message:
                    // the chip is in the colour of a request while so.
                    .when(asked, |chip| chip.text_color(cx.theme().warning))
                    .child(chip),
            )
            .children(asked.then(|| {
                design::button("code-cockpit-target-back", "Write a message", cx)
                    .small()
                    .ghost()
                    .tooltip("The box is for a message again. What you typed stays. (Esc)")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.cockpit.mode = BoxMode::Message;
                        cx.notify();
                    }))
            }));
        let (id, input) = (front.id.clone(), draft.clone());
        let empty = draft.read(cx).value().trim().is_empty();
        let row = h_flex()
            .w_full()
            .min_w_0()
            .items_end()
            .gap(t.space.compact)
            .child(
                div()
                    .id("code-cockpit-draft")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Textarea::new(&draft)
                            .aria_label(format!(
                                "{}{}",
                                readout::COCKPIT_MESSAGE_PREFIX,
                                front.name
                            ))
                            .w_full(),
                    ),
            )
            .child(
                design::primary_button("code-cockpit-send", "Send", cx)
                    .small()
                    .flex_shrink_0()
                    // Why it cannot be pressed, where it cannot: an empty box
                    // must not look like a button that does nothing.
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
                    .disabled(empty)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let prompt = input.read(cx).value().to_string();
                        view.cockpit_send(&id, prompt, false, window, cx);
                    })),
            );
        let open = front.id.clone();
        let under = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .children(self.cockpit_kept(seats, Some(&front.id), cx))
            .child(div().flex_1())
            .child(
                design::button("code-cockpit-attach", ATTACH, cx)
                    .small()
                    .ghost()
                    .icon(IconName::Paperclip)
                    .accessibility_label(format!(
                        "{ATTACH}: open the full conversation of {}",
                        front.name
                    ))
                    .tooltip("Files and pictures are added in the session's full conversation")
                    .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&open, cx))),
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
                .gap(t.space.hair)
                .child(head)
                .child(row)
                .children(self.goal_choice_panel("cockpit", &front.id, cx))
                .children(note.map(|note| {
                    caption(note.clone(), cx)
                        .id("code-cockpit-waiting")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(note)
                }))
                .children(self.cockpit_notice(cx))
                .child(under)
                .into_any_element(),
        )
    }

    /// Why what was typed in the box did not go (a command that needs the
    /// session open, a model that is not set up), said beside the box it was
    /// typed in. Code's own strip above the page leaves it to this line.
    fn cockpit_notice(&self, cx: &App) -> Option<AnyElement> {
        let notice = self.notice.clone()?;
        Some(
            caption(notice.clone(), cx)
                .id("code-cockpit-notice")
                .test_support()
                .role(Role::Alert)
                .aria_label(notice)
                .text_color(cx.theme().danger)
                .into_any_element(),
        )
    }

    /// "Draft kept for #2 garden": the other sessions of the project whose box
    /// holds words, each a way back to it. With a session in front, the words
    /// in the line that starts a session are named the same way.
    fn cockpit_kept(
        &self,
        seats: &[Seat],
        front: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let for_new = (front.is_some() && self.cockpit_line_words(cx)).then(|| {
            design::button("code-cockpit-kept-new-session", KEPT_FOR_NEW, cx)
                .small()
                .ghost()
                .accessibility_label(format!("{KEPT_FOR_NEW}. Show the line that starts one"))
                .tooltip("Back to all sessions, with what you typed to start one")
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
                let short = seat
                    .number
                    .map_or_else(|| seat.who.clone(), |number| format!("#{number}"));
                let words = format!("Draft kept for {short} {}", seat.place);
                let id = seat.id.clone();
                design::button(format!("code-cockpit-kept-{}", seat.id), words.clone(), cx)
                    .small()
                    .ghost()
                    .accessibility_label(format!("{words}. Show that session"))
                    .tooltip("Show that session, with what you typed for it")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.cockpit_show(Some(id.clone()), window, cx);
                    }))
                    .into_any_element()
            })
            .chain(for_new)
            .collect()
    }

    /// The line that starts a session, under the screen with none in front.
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
        let problem = self.cockpit.start_problem.clone().map(|words| {
            caption(words.clone(), cx)
                .id("code-cockpit-start-problem")
                .test_support()
                .role(Role::Alert)
                .aria_label(words)
                .text_color(cx.theme().danger)
        });
        let starting = self.cockpit.starting.clone().map(|title| {
            let words = format!("Starting: {title}");
            caption(words.clone(), cx)
                .id("code-cockpit-starting")
                .test_support()
                .role(Role::Status)
                .aria_label(words)
        });
        let kept = self.cockpit_kept(seats, None, cx);
        v_flex()
            .id("code-cockpit-start")
            .test_support()
            .role(Role::Group)
            .aria_label("Start a session")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.hair)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.compact)
                    .child(
                        div().flex_1().min_w_0().child(
                            Field::new(&input)
                                .id("code-cockpit-start-line")
                                .aria_label(readout::COCKPIT_START)
                                .w_full(),
                        ),
                    )
                    .child(
                        design::primary_button("code-cockpit-start-send", "Start", cx)
                            .small()
                            .flex_shrink_0()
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
                            .disabled(empty)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.cockpit_start(window, cx);
                            })),
                    ),
            )
            .children(starting)
            .children(problem)
            .children(self.cockpit_notice(cx))
            .children((!kept.is_empty()).then(|| {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .children(kept)
            }))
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
