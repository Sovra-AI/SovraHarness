//! The focus band and the decision card: what they say about the session in
//! front, and that an answer pressed there is held, then sent, and never taken in
//! the moment after the screen moved.
//!
//! These run inside the crate because they set the two times the reducer reads
//! (when answers count again, when a hold is due) instead of waiting for them.

use super::tests::{allow, asking, asks, desk, frames, happen, open_cockpit, sent};
use super::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Pixels, TestAppContext};
use sovra_core::code::engine::EngineSignIn;
use sovra_core::code::question::{QuestionOption, QuestionPrompt, QuestionReply};
use sovra_core::code::{CodeAnswer, CodeEvent, FileState, GitFile, GitStatus};

pub(super) fn code(shell: &Entity<Shell>, cx: &App) -> Entity<CodeView> {
    shell.read(cx).code_view.clone()
}

/// The moment after the screen moved is over: answers count.
pub(super) fn arm(shell: &Entity<Shell>, cx: &mut App) {
    code(shell, cx).update(cx, |view, cx| {
        view.cockpit.state.armed_at = Timestamp(0);
        cx.notify();
    });
}

/// The hold's five seconds are over.
pub(super) fn due(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    code(shell, cx).update(cx, |view, cx| {
        if let Some(hold) = &mut view.cockpit.state.hold {
            hold.due = Timestamp(0);
        }
        view.cockpit_tick(window, cx);
    });
}

pub(super) fn label(window: &Window, id: &'static str) -> String {
    window.find(id).label().unwrap_or_default().to_owned()
}

pub(super) fn started(id: &str, prompt: &str) -> CodeEvent {
    CodeEvent::TurnStarted {
        session_id: id.into(),
        prompt: prompt.into(),
    }
}

pub(super) fn ended(id: &str, error: Option<&str>) -> CodeEvent {
    CodeEvent::TurnEnded {
        session_id: id.into(),
        error: error.map(Into::into),
        undoable: false,
    }
}

fn answer(id: &str, call: &str, answer: CodeAnswer) -> CodeCommand {
    CodeCommand::Answer {
        session_id: id.into(),
        call_id: call.into(),
        answer,
    }
}

fn colour() -> QuestionPrompt {
    QuestionPrompt {
        header: "Colour".into(),
        question: "Which colour should the button be?".into(),
        options: vec![
            QuestionOption {
                label: "Green".into(),
                description: "Like the logo".into(),
            },
            QuestionOption {
                label: "Blue".into(),
                description: "Like the links".into(),
            },
        ],
        multiple: false,
    }
}

fn question(id: &str, call: &str, questions: Vec<QuestionPrompt>) -> [CodeEvent; 2] {
    [
        started(id, "Go"),
        CodeEvent::Question {
            session_id: id.into(),
            call_id: call.into(),
            questions: Some(questions),
        },
    ]
}

/// One file of the session's folder is changed and not saved.
pub(super) fn unsaved(id: &str) -> CodeEvent {
    CodeEvent::Git {
        session_id: id.into(),
        status: Some(GitStatus {
            branch: Some("main".into()),
            files: vec![GitFile {
                path: "menu.html".into(),
                original: None,
                staged: FileState::Unchanged,
                unstaged: FileState::Modified,
            }],
            ..Default::default()
        }),
    }
}

pub(super) fn held(shell: &Entity<Shell>, cx: &App) -> Option<(String, Vec<CodeCommand>, bool)> {
    code(shell, cx)
        .read(cx)
        .cockpit
        .state
        .hold
        .as_ref()
        .map(|hold| (hold.label.clone(), hold.commands.clone(), hold.stay))
}

pub(super) fn front(shell: &Entity<Shell>, cx: &App) -> Option<String> {
    code(shell, cx).read(cx).cockpit_front()
}

/// One of the three answers to a step, pressed on the card of `one` while `two`
/// waits behind it.
fn answered_on_the_card(
    button: &'static str,
    words: &str,
    said: CodeAnswer,
    cx: &mut TestAppContext,
) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert!(
            label(window, button).starts_with(words),
            "{button} says what it does: {}",
            label(window, button)
        );
        arm(&shell, cx);
        window.click(button, cx);
        frames(window, cx);
        assert_eq!(sent(&commands), Vec::new(), "held, not sent");
        assert_eq!(
            held(&shell, cx),
            Some((
                format!("{words} for #1 Claude"),
                vec![answer("one", "c1", said.clone())],
                false
            ))
        );
        assert_eq!(
            front(&shell, cx).as_deref(),
            Some("two"),
            "the next one that waits is already in front"
        );
        due(&shell, window, cx);
        assert_eq!(sent(&commands), vec![answer("one", "c1", said)]);
        assert_eq!(held(&shell, cx), None);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn allow_once_is_held_then_sent(cx: &mut TestAppContext) {
    answered_on_the_card("code-cockpit-allow", "Allow once", CodeAnswer::Allow, cx);
}

#[gpui_kit::test]
fn deny_is_held_then_sent(cx: &mut TestAppContext) {
    answered_on_the_card("code-cockpit-deny", "Deny", CodeAnswer::Decline, cx);
}

#[gpui_kit::test]
fn always_allow_is_offered_and_held(cx: &mut TestAppContext) {
    answered_on_the_card(
        "code-cockpit-always",
        "Always allow",
        CodeAnswer::AllowAlways,
        cx,
    );
}

#[gpui_kit::test]
fn a_click_straight_after_an_advance_does_nothing(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        // The Cockpit only just put this session in front.
        assert_eq!(
            label(window, "code-cockpit-actions"),
            "Answers, ready in a moment"
        );
        window.click("code-cockpit-allow", cx);
        frames(window, cx);
        assert_eq!(
            held(&shell, cx),
            None,
            "a press in that moment is not taken"
        );
        assert_eq!(
            label(window, "code-cockpit-said"),
            decide::TOO_SOON,
            "and the person is told why nothing happened"
        );

        arm(&shell, cx);
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-actions"), "Answers");
        window.click("code-cockpit-allow", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        // The same press again lands on the session that came in front.
        window.click("code-cockpit-allow", cx);
        window.click("code-cockpit-deny", cx);
        frames(window, cx);
        assert_eq!(
            held(&shell, cx).map(|(label, ..)| label).as_deref(),
            Some("Allow once for #1 Claude"),
            "only the first answer is held"
        );
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert_eq!(sent(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_long_request_scrolls_inside_the_card(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        let lines: Vec<String> = (1..=58)
            .map(|n| format!("    total += prices[{n}]  # line {n}"))
            .collect();
        let whole = format!("Run cat >> shop.py <<EOF\n{}\nEOF", lines.join("\n"));
        let mut call = asking("c1", "Run cat >> shop.py <<EOF total += prices[1]…");
        call.ask_about(&whole);
        happen(
            &shell,
            &[
                started("one", "Go"),
                CodeEvent::Call {
                    session_id: "one".into(),
                    call,
                },
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        let request = window.find("code-cockpit-request");
        assert!(
            request.label().unwrap_or_default().contains("# line 58"),
            "all of it is there to read"
        );
        let room = request.bounds();
        let page = window.find("code-cockpit").bounds();
        assert!(
            room.size.height < page.size.height,
            "it scrolls in a room of its own: {room:?} in {page:?}"
        );
        assert_eq!(label(window, "code-cockpit-request-more"), waiting::MORE);
        let allow = window.find("code-cockpit-allow").bounds();
        assert!(
            allow.top() >= room.bottom() && allow.bottom() <= page.bottom(),
            "the answers stay in sight under it: {allow:?}"
        );
        // Read to its end, it no longer says there is more.
        window.scroll(
            "code-cockpit-request",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                Pixels::ZERO,
                -Pixels::from(100_000_u32),
            )),
            cx,
        );
        frames(window, cx);
        assert!(window.try_find("code-cockpit-request-more").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn focus_band_names_the_session_place_goal_and_last_words(cx: &mut TestAppContext) {
    // A window tall enough for the line under the goal: a snug one gives
    // that line's room to the conversation (`laptop_tests`).
    let tall = gpui_kit::size(Pixels::from(1280_u32), Pixels::from(1000_u32));
    let (shell, window, commands) = tests::desk_of(cx, tall, 100);
    cx.update_window(window.into(), |_, window, cx| {
        // It started needing the person a little over four minutes ago.
        let now = crate::notifications_view::now().millis();
        shell.update(cx, |shell, _| {
            shell.state.code.clock = Timestamp(now - 4 * 60_000 - 5_000);
        });
        happen(
            &shell,
            &[
                started("one", "Fix the login page"),
                CodeEvent::Steered {
                    session_id: "one".into(),
                    prompt: "Use the blue button".into(),
                },
                CodeEvent::Call {
                    session_id: "one".into(),
                    call: asking("c1", "Run make bake"),
                },
            ],
            cx,
        );
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(label(window, "code-cockpit-who"), "#1 Claude");
        assert_eq!(
            label(window, "code-cockpit-pill"),
            "Needs you · waiting 4 min"
        );
        assert_eq!(
            label(window, "code-cockpit-place"),
            "Works in the project folder"
        );
        assert_eq!(
            label(window, "code-cockpit-goal"),
            "Goal: Fix the login page"
        );
        assert_eq!(
            label(window, "code-cockpit-context"),
            "You last said: “Use the blue button”"
        );
        assert_eq!(label(window, "code-cockpit-position"), "Needs you 1 of 2");
        assert_eq!(
            label(window, "code-cockpit-focus"),
            "In front: #1 Claude in project folder. Needs you · waiting 4 min"
        );

        // The next one that waits, and back. Nothing is answered by looking.
        window.click("code-cockpit-next", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert_eq!(label(window, "code-cockpit-position"), "Needs you 2 of 2");
        assert_eq!(label(window, "code-cockpit-goal"), "Goal: Go");
        window.click("code-cockpit-previous", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(sent(&commands), Vec::new());

        // The other ways on are behind More.
        assert!(window.try_find("code-cockpit-open-session").is_none());
        window.click("code-cockpit-more", cx);
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-open-session"),
            "Open the full conversation of #1 Claude"
        );
        assert!(window.try_find("code-cockpit-manage").is_some());
        window.click("code-cockpit-open-session", cx);
        assert_eq!(
            sent(&commands),
            vec![CodeCommand::Resume {
                session_id: "one".into()
            }]
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_session_without_a_goal_says_so(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_cockpit(&shell, window, cx);
        code(&shell, cx).update(cx, |view, cx| {
            view.cockpit_show(Some("two".into()), window, cx);
        });
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-goal"),
            "Goal: No goal yet. Give it something to do."
        );
        assert!(window.try_find("code-cockpit-context").is_none());
        assert_eq!(label(window, "code-cockpit-position"), "Nobody is waiting");
        assert_eq!(label(window, "code-cockpit-card-label"), "Idle");
        assert!(
            window.try_find("code-cockpit-actions").is_none(),
            "there is nothing to decide"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn tell_it_what_to_do_instead_sends_nothing_until_words_are_sent(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        // Not in the moment after the screen moved, like every answer here.
        window.click("code-cockpit-instead", cx);
        frames(window, cx);
        assert_eq!(sent(&commands), Vec::new());
        arm(&shell, cx);
        window.click("code-cockpit-instead", cx);
        frames(window, cx);
        // The Cockpit's own box is made ready for the words and takes the
        // keyboard. Nothing is answered, and no other page is opened.
        assert_eq!(sent(&commands), Vec::new(), "nothing is answered yet");
        let view = code(&shell, cx);
        assert_eq!(
            view.read(cx).cockpit.mode,
            BoxMode::Instead {
                call_id: "c1".into()
            }
        );
        assert_eq!(
            label(window, "code-cockpit-target"),
            "Instead of this step, for #1"
        );
        assert!(
            view.read(cx).drafts.get("one").is_some_and(|draft| draft
                .input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)),
            "the box has the keyboard"
        );
        assert!(window.try_find("code-cockpit").is_some());
        assert_eq!(held(&shell, cx), None);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_choice_is_answered_and_held(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &question("one", "q1", vec![colour()]), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(label(window, "code-cockpit-card-label"), "Asks");
        assert_eq!(
            label(window, "code-cockpit-card-about"),
            "Which colour should the button be?"
        );
        assert!(window.try_find("code-cockpit-choice-2").is_some());
        // The answers themselves look not ready while a press would not count,
        // and such a press is not taken.
        assert!(
            label(window, "code-cockpit-choices").ends_with(", ready in a moment"),
            "{}",
            label(window, "code-cockpit-choices")
        );
        window.click("code-cockpit-choice-1", cx);
        frames(window, cx);
        assert_eq!(held(&shell, cx), None);
        assert_eq!(label(window, "code-cockpit-said"), decide::TOO_SOON);
        assert!(window.try_find("code-cockpit-own-answer").is_some());
        assert!(
            window.try_find("code-question").is_none(),
            "one question with a few answers is answered by one press"
        );
        arm(&shell, cx);
        frames(window, cx);
        assert!(!label(window, "code-cockpit-choices").contains("ready in a moment"));
        window.click("code-cockpit-choice-1", cx);
        frames(window, cx);
        let reply = CodeCommand::AnswerQuestion {
            session_id: "one".into(),
            call_id: "q1".into(),
            reply: QuestionReply::Answered(vec![vec!["Green".into()]]),
        };
        assert_eq!(
            held(&shell, cx),
            Some((
                "Answer “Green” for #1 Claude".to_owned(),
                vec![reply.clone()],
                false
            ))
        );
        assert_eq!(sent(&commands), Vec::new(), "held, not sent");
        // Looked at again before it went out, its card offers nothing twice.
        code(&shell, cx).update(cx, |view, cx| {
            view.cockpit_show(Some("one".into()), window, cx);
        });
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-card-label"), "Sending");
        assert_eq!(
            label(window, "code-cockpit-card-about"),
            "Answer “Green” is on its way. Cancel it in the line below, or press Esc."
        );
        assert!(window.try_find("code-cockpit-choice-1").is_none());
        due(&shell, window, cx);
        assert_eq!(sent(&commands), vec![reply]);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn skip_for_now_shows_the_next_and_answers_nothing(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &question("one", "q1", vec![colour()]), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        // A second press meant for the question before must not skip this one.
        window.click("code-cockpit-skip", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        arm(&shell, cx);
        window.click("code-cockpit-skip", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert_eq!(held(&shell, cx), None);
        assert_eq!(sent(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_question_with_two_parts_uses_the_full_card(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        let size = QuestionPrompt {
            header: "Size".into(),
            question: "How big should it be?".into(),
            ..colour()
        };
        happen(&shell, &question("one", "q1", vec![colour(), size]), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(
            label(window, "code-cockpit-card-about"),
            "It has 2 questions for you"
        );
        assert!(window.try_find("code-question").is_some());
        assert!(window.try_find("code-cockpit-choice-1").is_none());
        // Its Send is held like every answer, so it looks not ready with them.
        assert_eq!(
            label(window, "code-cockpit-question"),
            "Its questions, ready in a moment"
        );
        window.click("code-question-0-0", cx);
        window.click("code-question-1-1", cx);
        frames(window, cx);
        arm(&shell, cx);
        window.click("code-question-send", cx);
        frames(window, cx);
        assert_eq!(sent(&commands), Vec::new(), "held like every answer here");
        assert_eq!(
            held(&shell, cx),
            Some((
                "Your answer for #1 Claude".to_owned(),
                vec![CodeCommand::AnswerQuestion {
                    session_id: "one".into(),
                    call_id: "q1".into(),
                    reply: QuestionReply::Answered(vec![vec!["Green".into()], vec!["Blue".into()]]),
                }],
                false
            ))
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn stuck_offers_a_hint_and_no_retry(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                ended("one", Some("The tests could not start.")),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        assert_eq!(label(window, "code-cockpit-card-label"), "Stuck");
        assert_eq!(label(window, "code-cockpit-hint"), "Give #1 Claude a hint");
        assert!(window.try_find("code-cockpit-leave").is_some());
        assert!(
            window.try_find_by_label("Try once more").is_none(),
            "there is nothing Sovra could try again"
        );
        assert!(window.try_find("code-cockpit-allow").is_none());
        arm(&shell, cx);
        window.click("code-cockpit-hint", cx);
        frames(window, cx);
        // A hint is what the person types: the box under the card is ready
        // for it, and nothing is sent to the session before that.
        assert_eq!(sent(&commands), Vec::new());
        let view = code(&shell, cx);
        assert_eq!(view.read(cx).cockpit.mode, BoxMode::Message);
        assert!(
            view.read(cx).drafts.get("one").is_some_and(|draft| draft
                .input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)),
            "the box has the keyboard"
        );
        assert!(window.try_find("code-cockpit").is_some());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn leave_it_for_now_shows_the_next(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                ended("one", Some("The tests could not start.")),
                started("two", "Go"),
                ended("two", None),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        assert_eq!(
            front(&shell, cx).as_deref(),
            Some("one"),
            "stuck comes first"
        );
        arm(&shell, cx);
        window.click("code-cockpit-leave", cx);
        frames(window, cx);
        assert_eq!(
            sent(&commands),
            vec![CodeCommand::Seen {
                session_id: "one".into()
            }],
            "sent at once: there is nothing to take back"
        );
        assert_eq!(held(&shell, cx), None);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert_eq!(label(window, "code-cockpit-card-label"), "Finished");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn ready_offers_save_changes_with_a_proposed_message(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Add a soup page to the menu"),
                ended("one", None),
                unsaved("one"),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        assert_eq!(label(window, "code-cockpit-card-label"), "Finished");
        assert_eq!(
            label(window, "code-cockpit-card-about"),
            "Not saved yet: 1 file changed"
        );
        assert_eq!(
            label(window, "code-cockpit-save"),
            "Save the changes of #1 Claude"
        );
        assert!(window.try_find("code-cockpit-save-message").is_some());
        let view = code(&shell, cx);
        let proposed = view
            .read(cx)
            .cockpit
            .save_message
            .as_ref()
            .map(|saving| saving.input.read(cx).value().to_string());
        assert_eq!(proposed.as_deref(), Some("Add a soup page to the menu"));
        assert!(window.try_find("code-cockpit-leave").is_some());
        assert_eq!(sent(&commands), Vec::new());

        // Saved: there is nothing to save, and the card says so.
        happen(
            &shell,
            &[CodeEvent::Git {
                session_id: "one".into(),
                status: Some(GitStatus::default()),
            }],
            cx,
        );
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-card-about"),
            "All changes saved"
        );
        assert_eq!(
            label(window, "code-cockpit-save"),
            "Save changes, not available: There is nothing to save: every change is saved."
        );
        assert!(window.try_find("code-cockpit-save-message").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn save_changes_is_held_and_the_session_stays_in_front(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Add a soup page to the menu"),
                ended("one", None),
                unsaved("one"),
                started("two", "Go"),
                ended("two", None),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        arm(&shell, cx);
        window.click("code-cockpit-save", cx);
        frames(window, cx);
        let save = CodeCommand::GitCommit {
            session_id: "one".into(),
            message: "Add a soup page to the menu".into(),
        };
        assert_eq!(
            held(&shell, cx),
            Some((
                "Save changes for #1 Claude".to_owned(),
                vec![save.clone()],
                true
            ))
        );
        assert_eq!(sent(&commands), Vec::new(), "held, not sent");
        assert_eq!(
            front(&shell, cx).as_deref(),
            Some("one"),
            "saving answers nothing it asked: it stays in front"
        );
        assert_eq!(label(window, "code-cockpit-card-label"), "Finished");
        due(&shell, window, cx);
        assert_eq!(sent(&commands), vec![save]);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_working_session_is_stopped_at_once(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        open_cockpit(&shell, window, cx);
        code(&shell, cx).update(cx, |view, cx| {
            view.cockpit_show(Some("one".into()), window, cx);
        });
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-card-label"), "Working");
        window.click("code-cockpit-stop", cx);
        assert_eq!(
            sent(&commands),
            Vec::new(),
            "not in the moment after it came in front"
        );
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-said"), decide::TOO_SOON);
        arm(&shell, cx);
        window.click("code-cockpit-stop", cx);
        assert_eq!(
            sent(&commands),
            vec![CodeCommand::Stop {
                session_id: "one".into()
            }]
        );
        assert_eq!(held(&shell, cx), None);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_session_that_needs_sign_in_shows_the_sign_in_strip(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        assert!(window.try_find("code-sign-in-strip-claude").is_none());
        happen(
            &shell,
            &[CodeEvent::EngineSignIn {
                engine: "claude".into(),
                sign_in: Some(EngineSignIn::Needed),
            }],
            cx,
        );
        frames(window, cx);
        let strip = window.find("code-sign-in-strip-claude").bounds();
        let card = window.find("code-cockpit-card").bounds();
        assert!(
            strip.bottom() <= card.top(),
            "the way to sign in stands above the card: {strip:?} over {card:?}"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn instead_from_a_sessions_card_opens_the_conversations_more_choices(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("two", "c2"), cx);
        let view = code(&shell, cx);
        view.update(cx, |view, cx| {
            view.instead_from_card("two", "c2", window, cx);
        });
        assert!(
            view.read(cx).expanded.contains("more:two:c2"),
            "the key the conversation's More choices reads"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn allow_is_one_answer_the_runtime_gets_once(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        window.click("code-cockpit-allow", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx), None, "nothing else waits");
        due(&shell, window, cx);
        due(&shell, window, cx);
        assert_eq!(sent(&commands), vec![allow("one", "c1")], "exactly once");
    })
    .expect("the window is open");
}

/// Sovra closed while `id` worked, between two of its steps.
fn interrupted(id: &str) -> CodeEvent {
    use sovra_core::code::unfinished::{History, Interrupted, RunId, Unfinished};
    CodeEvent::Unfinished {
        session_id: id.into(),
        interrupted: Some(Interrupted::Known(Box::new(Unfinished::new(
            id.into(),
            1,
            "Publish the garden site",
            None,
            History::WithEngine,
            RunId::new(&"b".repeat(64)).expect("a run id"),
        )))),
    }
}

#[gpui_kit::test]
fn an_interrupted_session_carries_on_after_the_hold_or_is_left_at_once(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[interrupted("one"), interrupted("two")], cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(label(window, "code-cockpit-card-label"), "Interrupted");
        assert_eq!(
            label(window, "code-cockpit-carry-on"),
            "Carry on with #1 Claude"
        );
        arm(&shell, cx);
        window.click("code-cockpit-carry-on", cx);
        frames(window, cx);
        let carry_on = CodeCommand::CarryOn {
            session_id: "one".into(),
        };
        assert_eq!(
            held(&shell, cx),
            Some((
                "Carry on for #1 Claude".to_owned(),
                vec![carry_on.clone()],
                false
            ))
        );
        assert_eq!(sent(&commands), Vec::new(), "held, not sent");
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));

        // Leaving one as it is has nothing to take back: it is sent at once.
        arm(&shell, cx);
        window.click("code-cockpit-leave-it", cx);
        frames(window, cx);
        let leave_it = CodeCommand::LeaveIt {
            session_id: "two".into(),
        };
        let mut all = sent(&commands);
        assert!(all.contains(&leave_it), "sent at once: {all:?}");
        due(&shell, window, cx);
        all.extend(sent(&commands));
        assert_eq!(all.len(), 2, "each goes out once: {all:?}");
        assert!(all.contains(&carry_on) && all.contains(&leave_it));
    })
    .expect("the window is open");
}
