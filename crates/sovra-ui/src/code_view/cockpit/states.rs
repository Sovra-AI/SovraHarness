//! The decision card for everything but a step that waits to be allowed: a
//! question, an interrupted or stuck session, finished work with **Save
//! changes** and **Bring into project**, and a session that works.

use super::card::{Parts, more_after_words, not_yet};
use super::*;
use crate::code_view::agents::caption;
use crate::code_view::waiting::note;
use crate::design::FitsPane as _;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::Input as Field;
use sovra_core::code::cockpit::{CopyState, Save};
use sovra_core::code::plain;
use sovra_core::code::question::{QuestionPrompt, QuestionReply};
use sovra_core::code::unfinished;

/// Said on the card of a session that works. The Cockpit has no message box of
/// its own yet, so the words name the place that has one.
const WORKING: &str =
    "It does not need you. A message sent in its full conversation is read at its next step.";
/// Said under the last words of a finished session when the card holds only
/// their start.
const SAID_CUT: &str =
    "That is the start of what it said. Open the full conversation, under More, to read all of it.";
/// Said on the card of a session Sovra closed on.
const INTERRUPTED: &str = "Sovra closed while it was working. Carry on lets it first check what its last steps did before it goes on.";

/// "6 files changed", or nothing when Sovra saw none change.
fn files_words(files: usize) -> Option<String> {
    match files {
        0 => None,
        1 => Some("1 file changed".to_owned()),
        files => Some(format!("{files} files changed")),
    }
}

/// The letter a choice is known by on the card: A for the first.
fn letter(index: usize) -> String {
    u8::try_from(index)
        .ok()
        .and_then(|index| b'A'.checked_add(index))
        .filter(u8::is_ascii_uppercase)
        .map_or_else(
            || (index + 1).to_string(),
            |byte| char::from(byte).to_string(),
        )
}

impl CodeView {
    /// It asks a question. One question with a few answers is answered by one
    /// press; anything else gets the conversation's own question card.
    #[expect(
        clippy::too_many_arguments,
        reason = "the fields of one card variant, and how solid its answers are"
    )]
    pub(super) fn cockpit_ask(
        &mut self,
        front: &Front,
        call_id: &str,
        questions: &[QuestionPrompt],
        simple: bool,
        more_after: usize,
        dim: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Parts {
        let t = design::tokens(cx);
        let after = more_after_words(more_after).map(|words| {
            caption(words.clone(), cx)
                .id("code-cockpit-more-after")
                .test_support()
                .role(Role::Note)
                .aria_label(words)
                .into_any_element()
        });
        let only = questions.first().filter(|_| simple);
        let Some(question) = only else {
            let about = match questions.len() {
                1 => "It has a question for you".to_owned(),
                count => format!("It has {count} questions for you"),
            };
            let mut parts = Parts::new("Asks", about);
            // Its Send and its Skip are held like every answer here, so in the
            // moment a press would not count the whole of it looks so.
            parts.body.push(
                div()
                    .id("code-cockpit-question")
                    .test_support()
                    .role(Role::Group)
                    .aria_label(not_yet("Its questions", dim))
                    .w_full()
                    .min_w_0()
                    .when_some(dim, gpui_kit::Styled::opacity)
                    .child(self.question_card(&front.id, call_id, questions, cx))
                    .into_any_element(),
            );
            parts.body.extend(after);
            return parts;
        };
        let mut parts = Parts::new("Asks", question.question.trim());
        let mut choices = h_flex()
            .id("code-cockpit-choices")
            .test_support()
            .role(Role::Group)
            .aria_label(not_yet(
                readout::question_label(&question.header, &question.question),
                dim,
            ))
            // Not taken in the moment after the screen moved, and drawn so.
            .when_some(dim, gpui_kit::Styled::opacity)
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_stretch()
            .gap(t.space.small);
        for (index, option) in question.options.iter().enumerate() {
            let (session_id, call, name) =
                (front.id.clone(), call_id.to_owned(), front.name.clone());
            let label = option.label.clone();
            choices = choices.child(
                design::button(format!("code-cockpit-choice-{}", index + 1), "", cx)
                    .h_auto()
                    .p(t.space.small)
                    .prefer_width(t.layout.card_min_width)
                    .accessibility_label(readout::option_label(&question.header, &option.label))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(t.space.small)
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .sovra_text(TextRole::Item, cx)
                                    .text_color(t.text_secondary)
                                    .child(letter(index)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .sovra_text(TextRole::Item, cx)
                                            .child(option.label.clone()),
                                    )
                                    .children((!option.description.trim().is_empty()).then(|| {
                                        caption(option.description.clone(), cx).into_any_element()
                                    })),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.cockpit_decide(
                            Decision {
                                session_id: session_id.clone(),
                                call_id: Some(call.clone()),
                                commands: vec![CodeCommand::AnswerQuestion {
                                    session_id: session_id.clone(),
                                    call_id: call.clone(),
                                    reply: QuestionReply::Answered(vec![vec![label.clone()]]),
                                }],
                                label: format!("Answer “{label}” for {name}"),
                                draft: None,
                                origin: Origin::Card,
                                stay: false,
                            },
                            window,
                            cx,
                        );
                    })),
            );
        }
        if !question.options.is_empty() {
            parts.body.push(choices.into_any_element());
        }
        parts.body.extend(after);
        let call = call_id.to_owned();
        parts.actions = vec![
            design::button("code-cockpit-own-answer", "Type your own answer", cx)
                .small()
                .ghost()
                .tooltip(
                    "Opens its full conversation, where the question has a box for your own words",
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.cockpit_to_box(
                        BoxMode::OwnAnswer {
                            call_id: call.clone(),
                        },
                        window,
                        cx,
                    );
                }))
                .into_any_element(),
            design::button("code-cockpit-skip", "Skip for now", cx)
                .small()
                .ghost()
                .tooltip("Show the next session that waits. This one keeps waiting.")
                .on_click(cx.listener(|view, _, window, cx| {
                    // A second press meant for this question must not skip the
                    // one that came in front.
                    if view.cockpit_too_soon(cx) {
                        return;
                    }
                    view.cockpit_step(true, window, cx);
                }))
                .into_any_element(),
        ];
        parts
    }

    /// Sovra closed while it worked: carry on, or leave it as it is.
    pub(super) fn cockpit_interrupted(front: &Front, line: &str, cx: &mut Context<Self>) -> Parts {
        // What the Sessions list says of it, which names what may have happened.
        let about = front
            .row
            .interruption
            .clone()
            .unwrap_or_else(|| line.to_owned());
        let mut parts = Parts::new("Interrupted", about);
        parts.body.push(caption(INTERRUPTED, cx).into_any_element());
        let (session_id, name) = (front.id.clone(), front.name.clone());
        let carry_on =
            design::primary_button("code-cockpit-carry-on", unfinished::CARRY_ON_SHOWN, cx)
                .accessibility_label(format!("Carry on with {}", front.name))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.cockpit_decide(
                        Decision {
                            session_id: session_id.clone(),
                            call_id: None,
                            commands: vec![CodeCommand::CarryOn {
                                session_id: session_id.clone(),
                            }],
                            label: format!("Carry on for {name}"),
                            draft: None,
                            origin: Origin::Card,
                            stay: false,
                        },
                        window,
                        cx,
                    );
                }));
        let (session_id, name) = (front.id.clone(), front.name.clone());
        let leave = design::button("code-cockpit-leave-it", "Leave it", cx)
            .ghost()
            .accessibility_label(format!("Leave {} as it is", front.name))
            .tooltip("It stays as it is. Its conversation and its work are kept.")
            .on_click(cx.listener(move |view, _, window, cx| {
                view.cockpit_done(
                    &session_id,
                    format!("Left {name} as it is"),
                    vec![CodeCommand::LeaveIt {
                        session_id: session_id.clone(),
                    }],
                    window,
                    cx,
                );
            }));
        parts.actions = vec![carry_on.into_any_element(), leave.into_any_element()];
        parts
    }

    /// Its last request did not work: a hint, or not now. There is nothing to
    /// try again, so that is not offered.
    pub(super) fn cockpit_stuck(front: &Front, line: &str, cx: &mut Context<Self>) -> Parts {
        let mut parts = Parts::new("Stuck", line);
        let hint = design::primary_button("code-cockpit-hint", plain::GIVE_A_HINT.label, cx)
            // Where the hint is typed, until the Cockpit has its own box.
            .tooltip(format!(
                "{} Opens its full conversation for your words.",
                plain::GIVE_A_HINT.explains
            ))
            .accessibility_label(format!("Give {} a hint", front.name))
            .on_click(cx.listener(|view, _, window, cx| {
                view.cockpit_to_box(BoxMode::Message, window, cx);
            }));
        parts.actions = vec![hint.into_any_element(), Self::cockpit_leave(front, cx)];
        parts
    }

    /// **Leave it for now**: off what needs the person, with nothing sent to it.
    fn cockpit_leave(front: &Front, cx: &mut Context<Self>) -> AnyElement {
        let (session_id, name) = (front.id.clone(), front.name.clone());
        design::button("code-cockpit-leave", plain::LEAVE_FOR_NOW.label, cx)
            .ghost()
            .tooltip(plain::LEAVE_FOR_NOW.explains)
            .accessibility_label(format!("Leave {} for now", front.name))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.cockpit_done(
                    &session_id,
                    format!("Left {name} for now"),
                    vec![CodeCommand::Seen {
                        session_id: session_id.clone(),
                    }],
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }

    /// It finished: what it said, whether its changes are saved, and the ways to
    /// keep them (**Save changes**, **Bring into project**).
    pub(super) fn cockpit_ready(
        &mut self,
        front: &Front,
        said: &str,
        files: usize,
        copy: CopyState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Parts {
        let t = design::tokens(cx);
        let facts: Vec<String> = files_words(files)
            .into_iter()
            .chain([front.changes.clone()])
            .collect();
        let mut parts = Parts::new("Finished", facts.join(" · "));
        if !said.is_empty() {
            // The whole of its last words, which can be long: read in a room
            // like the request's, to the end with the keyboard too.
            let inside = div()
                .rounded(t.radius.small)
                .border_1()
                .border_color(design::unseen())
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .child(said.to_owned());
            let (room, more) = self.cockpit_room(
                Room::ItSaid,
                &front.id,
                ("code-cockpit-it-said", "code-cockpit-it-said-more"),
                format!("It said: {said}"),
                inside,
                window,
                cx,
            );
            parts.body.push(room);
            parts.body.extend(more);
            if front.said_cut {
                // The board keeps the start of a reply: never cut without a sign.
                parts.body.push(note(
                    "code-cockpit-it-said-cut".to_owned(),
                    SAID_CUT.to_owned(),
                    cx,
                ));
            }
        }
        // A save that did not work, and why unsaved work cannot be saved now:
        // said in sight, with the way on, never a dead button alone.
        if let Some(trouble) = &front.trouble {
            parts.body.push(
                caption(trouble.clone(), cx)
                    .id("code-cockpit-save-failed")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(trouble.clone())
                    .whitespace_normal()
                    .text_color(cx.theme().danger)
                    .into_any_element(),
            );
        }
        if let Some(why) = front.save.caption() {
            parts.body.push(
                caption(why, cx)
                    .id("code-cockpit-save-why-not")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(why)
                    .whitespace_normal()
                    .into_any_element(),
            );
        }
        match copy {
            // The note, the question before it goes in and why it did not go in
            // last time are the conversation's own, word for word.
            CopyState::ToBringIn => parts.body.extend(self.copy_note(&front.id, cx)),
            CopyState::ProjectFolder | CopyState::BroughtIn => {}
        }
        let can_save = front.save == Save::Ready;
        let field = can_save.then(|| self.cockpit_save_field(front, window, cx));
        self.cockpit.save_message.take_if(|_| field.is_none());
        parts.field = field;
        let session_id = front.id.clone();
        parts.actions = vec![
            design::button("code-cockpit-save", plain::SAVE_CHANGES.label, cx)
                .when(can_save, ButtonVariants::primary)
                .icon(IconName::GitCommitHorizontal)
                // Why it cannot be pressed, where it cannot.
                .tooltip(front.save.why_not().unwrap_or(plain::SAVE_CHANGES.explains))
                .accessibility_label(match front.save.why_not() {
                    None => format!("Save the changes of {}", front.name),
                    Some(why) => format!("Save changes, not available: {why}"),
                })
                .disabled(!can_save)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.cockpit_save(&session_id, Origin::Card, window, cx);
                }))
                .into_any_element(),
            Self::cockpit_leave(front, cx),
        ];
        parts
    }

    /// The message the save is made under, proposed from the goal and the
    /// person's to change.
    fn cockpit_save_field(
        &mut self,
        front: &Front,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let known = self
            .cockpit
            .save_message
            .as_ref()
            .filter(|saving| saving.session_id == front.id)
            .map(|saving| saving.input.clone());
        let input = known.unwrap_or_else(|| {
            let proposed = front.save_as.clone();
            let input = cx.new(|cx| {
                let mut state =
                    InputState::new(window, cx).placeholder("What changed, in a few words");
                state.set_value(proposed, window, cx);
                state
            });
            let session_id = front.id.clone();
            let enter = cx.subscribe_in(
                &input,
                window,
                move |view, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        // Decided in the box, so the keyboard stays there.
                        view.cockpit_save(&session_id, Origin::Box, window, cx);
                    }
                },
            );
            self.cockpit.save_message = Some(SaveAs {
                session_id: front.id.clone(),
                proposed: front.save_as.clone(),
                input: input.clone(),
                _enter: enter,
            });
            input
        });
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("Saves as"),
            )
            .child(
                div().prefer_width(t.layout.filter_width).child(
                    Field::new(&input)
                        .id("code-cockpit-save-message")
                        .aria_label(format!(
                            "The message the changes of {} are saved under",
                            front.name
                        ))
                        .w_full(),
                ),
            )
            .into_any_element()
    }

    /// **Save changes**: held like every decision, and the session stays in
    /// front, since saving answers nothing it asked.
    fn cockpit_save(
        &mut self,
        session_id: &str,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(saving) = self
            .cockpit
            .save_message
            .as_ref()
            .filter(|saving| saving.session_id == session_id)
        else {
            return;
        };
        let typed = saving.input.read(cx).value().trim().to_owned();
        // An emptied box saves under what was proposed: a save needs a message.
        let message = if typed.is_empty() {
            saving.proposed.clone()
        } else {
            typed
        };
        let name = self.cockpit_name(session_id, cx);
        self.cockpit_decide(
            Decision {
                session_id: session_id.to_owned(),
                call_id: None,
                commands: vec![CodeCommand::GitCommit {
                    session_id: session_id.to_owned(),
                    message,
                }],
                label: format!("Save changes for {name}"),
                draft: None,
                origin,
                stay: true,
            },
            window,
            cx,
        );
    }

    /// It works and needs nothing: what it is doing, and **Stop**.
    pub(super) fn cockpit_working(
        front: &Front,
        doing: &str,
        dim: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Parts {
        let mut parts = Parts::new("Working", doing);
        let (session_id, name) = (front.id.clone(), front.name.clone());
        let stop = design::button("code-cockpit-stop", "Stop", cx)
            .small()
            .ghost()
            .icon(IconName::Square)
            .accessibility_label(format!("Stop {}", front.name))
            .tooltip("Stop what it is doing. Its changes are kept.")
            .on_click(cx.listener(move |view, _, window, cx| {
                // Not in the moment after the screen moved: the press was
                // meant for the session before.
                if view.cockpit_too_soon(cx) {
                    return;
                }
                view.dispatch(
                    CodeCommand::Stop {
                        session_id: session_id.clone(),
                    },
                    cx,
                );
                view.cockpit_done(
                    &session_id,
                    format!("Stopped {name}"),
                    Vec::new(),
                    window,
                    cx,
                );
            }));
        parts.beside = Some(
            // Drawn as not ready for as long as it would not take the press.
            div()
                .flex_shrink_0()
                .when_some(dim, gpui_kit::Styled::opacity)
                .child(stop)
                .into_any_element(),
        );
        parts.body.push(caption(WORKING, cx).into_any_element());
        parts
    }
}
