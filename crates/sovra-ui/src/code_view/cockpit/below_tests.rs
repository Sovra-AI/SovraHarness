//! What stands beside and under the card: the rail of files and changes, the
//! line of a held answer with Cancel and Send now, the line of a request that
//! arrived, and the screen with no session in front.

use super::card_tests::{arm, code, due, front, held, label, started};
use super::tests::{
    allow, asking, asks, desk, desk_of, frames, happen, hold_allow, open_cockpit, sent,
};
use super::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use sovra_core::code::{CallState, CodeEvent, FileChange, FileState, GitFile, GitStatus};

/// A step of `id` that changes the file at `path`.
fn changes(id: &str, call: &str, state: CallState, path: &str) -> CodeEvent {
    let mut step = asking(call, &format!("Edit {path}"));
    step.state = state;
    step.change = Some(FileChange::between(path, None, "x"));
    CodeEvent::Call {
        session_id: id.into(),
        call: step,
    }
}

fn git(id: &str, files: &[&str]) -> CodeEvent {
    CodeEvent::Git {
        session_id: id.into(),
        status: Some(GitStatus {
            branch: Some("main".into()),
            files: files
                .iter()
                .map(|path| GitFile {
                    path: (*path).into(),
                    original: None,
                    staged: FileState::Unchanged,
                    unstaged: FileState::Modified,
                })
                .collect(),
            ..Default::default()
        }),
    }
}

#[gpui_kit::test]
fn the_rail_lists_the_files_and_marks_the_pending_one(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(
            &shell,
            &[
                started("one", "Go"),
                changes("one", "d1", CallState::Done, "menu.html"),
                changes("one", "d2", CallState::Done, "src/shop/cart.ts"),
                changes("one", "c1", CallState::Asking, "src/shop/cart.ts"),
            ],
            cx,
        );
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(label(window, "code-cockpit-files"), "Files edited: 2");
        assert_eq!(
            label(window, "code-cockpit-file-0"),
            "src/shop/cart.ts: 1 added, 0 removed. This step changes it",
            "the file the request is about is first, with its counts and why"
        );
        assert_eq!(label(window, "code-cockpit-file-1"), "menu.html");
        let (pending, other) = (
            window.find("code-cockpit-file-0").bounds(),
            window.find("code-cockpit-file-1").bounds(),
        );
        assert!(
            pending.bottom() <= other.top(),
            "{pending:?} over {other:?}"
        );
        assert!(
            window.try_find("code-cockpit-checks").is_none(),
            "nothing is said of checks until Sovra reads what a test run reported"
        );
        // Beside the card, as in the design, in an ordinary window.
        let rail = window.find("code-cockpit-rail").bounds();
        let card = window.find("code-cockpit-card").bounds();
        assert!(
            rail.left() >= card.right(),
            "the rail is beside the card: {rail:?} and {card:?}"
        );
        assert!(window.try_find("code-cockpit-conversation").is_some());

        // A session that changed nothing says so.
        code(&shell, cx).update(cx, |view, cx| {
            view.cockpit_show(Some("two".into()), window, cx);
        });
        frames(window, cx);
        assert_eq!(label(window, "code-cockpit-files"), "Files edited: none");
        assert_eq!(
            label(window, "code-cockpit-no-files"),
            "Nothing changed yet."
        );
        assert!(window.try_find("code-cockpit-file-0").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_rail_says_whether_changes_are_saved(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(
            label(window, "code-cockpit-changes"),
            "Changes: Checking whether its changes are saved…"
        );
        happen(&shell, &[git("one", &["menu.html", "style.css"])], cx);
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-changes"),
            "Changes: Not saved yet: 2 files changed in the project folder."
        );
        happen(&shell, &[git("one", &[])], cx);
        frames(window, cx);
        assert!(
            window.try_find("code-cockpit-changes").is_none(),
            "a session that changed nothing, with every change saved, has nothing to say"
        );
    })
    .expect("the window is open");
}

/// `one` and `two` wait, `one` in front, and **Allow once** was just pressed.
fn allowed(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    happen(shell, &asks("one", "c1"), cx);
    happen(shell, &asks("two", "c2"), cx);
    open_cockpit(shell, window, cx);
    arm(shell, cx);
    window.click("code-cockpit-allow", cx);
    frames(window, cx);
}

#[gpui_kit::test]
fn cancel_within_the_hold_sends_nothing(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        allowed(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert_eq!(
            label(window, "code-cockpit-hold"),
            "Allow once for #1 Claude · sends in 5 s. Now showing #2 Claude."
        );
        assert!(window.try_find("code-cockpit-sent").is_none());
        window.click("code-cockpit-cancel", cx);
        frames(window, cx);
        assert_eq!(sent(&commands), Vec::new(), "nothing was sent");
        assert_eq!(held(&shell, cx), None);
        assert_eq!(
            front(&shell, cx).as_deref(),
            Some("one"),
            "back where it was"
        );
        assert!(window.try_find("code-cockpit-hold").is_none());
        assert_eq!(
            label(window, "code-cockpit-said"),
            "Cancelled. Nothing was sent. Now showing #1 Claude."
        );
        // The request is still there to answer.
        assert!(window.try_find("code-cockpit-allow").is_some());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn send_now_sends_at_once(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        allowed(&shell, window, cx);
        assert_eq!(sent(&commands), Vec::new(), "held first");
        window.click("code-cockpit-send-now", cx);
        frames(window, cx);
        assert_eq!(sent(&commands), vec![allow("one", "c1")]);
        assert!(window.try_find("code-cockpit-hold").is_none());
        assert_eq!(
            label(window, "code-cockpit-sent"),
            "Sent: Allow once for #1 Claude."
        );
        // The way back to the session that was answered.
        assert_eq!(label(window, "code-cockpit-back"), "Back to #1");
        window.click("code-cockpit-back", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert!(window.try_find("code-cockpit-sent").is_none());
        assert_eq!(sent(&commands), Vec::new(), "going back sends nothing");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_line_of_what_was_sent_can_be_put_away(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        allowed(&shell, window, cx);
        window.click("code-cockpit-send-now", cx);
        frames(window, cx);
        window.click("code-cockpit-dismiss-sent", cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-sent").is_none());
        assert_eq!(front(&shell, cx).as_deref(), Some("two"), "nothing moved");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_hold_is_sent_when_due_and_the_ticker_stops(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        allowed(&shell, window, cx);
        assert!(
            code(&shell, cx).read(cx).cockpit.hold_ticker.is_some(),
            "time is watched while an answer is held"
        );
        due(&shell, window, cx);
        assert_eq!(sent(&commands), vec![allow("one", "c1")]);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-hold").is_none());
        // Once the session shows it was answered, nothing is left to wait for.
        let mut runs = asking("c1", "Run make bake");
        runs.state = CallState::Running;
        happen(
            &shell,
            &[CodeEvent::Call {
                session_id: "one".into(),
                call: runs,
            }],
            cx,
        );
        frames(window, cx);
        assert!(code(&shell, cx).read(cx).cockpit.hold_ticker.is_none());
        assert_eq!(sent(&commands), Vec::new(), "sent once");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_held_answer_that_was_answered_elsewhere_says_why_it_was_not_sent(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        allowed(&shell, window, cx);
        let mut runs = asking("c1", "Run make bake");
        runs.state = CallState::Running;
        happen(
            &shell,
            &[CodeEvent::Call {
                session_id: "one".into(),
                call: runs,
            }],
            cx,
        );
        frames(window, cx);
        assert_eq!(sent(&commands), Vec::new());
        assert!(window.try_find("code-cockpit-hold").is_none());
        assert_eq!(
            label(window, "code-cockpit-note"),
            "#1 Claude was already answered. Nothing was sent."
        );
        window.click("code-cockpit-dismiss-note", cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-note").is_none());
    })
    .expect("the window is open");
}

/// With a session in front a new request is one line, whatever the person is
/// doing, and what they typed for that session is untouched. That a request
/// does not take a *clear* screen from someone typing is the reducer's rule
/// (`a_new_request_waits_as_an_arrival_while_typing` in core); the page can
/// only show it once the calm screen has a box to type in.
#[gpui_kit::test]
fn a_request_never_replaces_the_session_in_front(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        // Half a sentence for the session in front.
        let view = code(&shell, cx);
        let draft = view.update(cx, |view, cx| {
            let session = view.session_summary("one", cx).expect("it is listed");
            view.draft(&session, window, cx)
        });
        draft.update(cx, |input, cx| {
            input.set_value("Use the green from the", window, cx);
        });
        assert!(view.read(cx).cockpit_typing(cx));
        happen(&shell, &asks("two", "c2"), cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"), "nothing moved");
        assert_eq!(
            label(window, "code-cockpit-arrival"),
            "#2 Claude needs you. Nothing here moves. It is 2 of 2 in line."
        );
        assert_eq!(
            draft.read(cx).value().to_string(),
            "Use the green from the",
            "what was typed is untouched"
        );
        // Put away, it keeps waiting in line.
        window.click("code-cockpit-dismiss-arrival", cx);
        frames(window, cx);
        assert!(window.try_find("code-cockpit-arrival").is_none());
        assert_eq!(view.read(cx).cockpit_waiting(cx), 2);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn show_it_brings_the_arrival_in_front(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        happen(&shell, &asks("two", "c2"), cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        window.click("code-cockpit-show-arrival", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert!(window.try_find("code-cockpit-arrival").is_none());
        assert_eq!(label(window, "code-cockpit-said"), "Now showing #2 Claude.");
        assert_eq!(sent(&commands), Vec::new(), "looking answers nothing");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn all_clear_lists_what_everyone_is_working_on(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Fix the login form")], cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx), None);
        assert_eq!(
            label(window, "code-cockpit-calm-heading"),
            "Nothing needs you"
        );
        assert_eq!(
            label(window, "code-cockpit-calm-line"),
            "1 working, 1 idle. This screen changes the moment one of them asks."
        );
        let one = label(window, "code-cockpit-calm-row-one");
        assert!(
            one.starts_with("Show #1 Claude in ") && one.contains("Goal: Fix the login form"),
            "{one}"
        );
        assert!(window.try_find("code-cockpit-calm-row-two").is_some());
        assert!(
            window.try_find("code-cockpit-calm-row-soup").is_none(),
            "only this project's sessions"
        );
        assert!(window.try_find("code-cockpit-head").is_none());
        assert!(window.try_find("code-cockpit-card").is_none());
        assert!(window.try_find("code-cockpit-rail").is_none());

        // A row puts its session in front.
        window.click("code-cockpit-calm-row-two", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert!(window.try_find("code-cockpit-calm").is_none());
        assert!(window.try_find("code-cockpit-card").is_some());
        assert_eq!(sent(&commands), Vec::new());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_new_request_takes_the_clear_screen(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_cockpit(&shell, window, cx);
        assert!(window.try_find("code-cockpit-calm").is_some());
        happen(&shell, &asks("two", "c2"), cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("two"));
        assert!(window.try_find("code-cockpit-calm").is_none());
        assert_eq!(
            label(window, "code-cockpit-said"),
            "#2 Claude needs you. Now showing it."
        );
        assert!(
            !code(&shell, cx)
                .read(cx)
                .cockpit
                .state
                .armed(crate::notifications_view::now()),
            "a key on its way down answers nothing"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn all_sessions_has_the_way_back_to_what_needs_you(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        window.click("code-cockpit-all", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx), None);
        assert_eq!(label(window, "code-cockpit-calm-heading"), "All sessions");
        assert_eq!(label(window, "code-cockpit-calm-line"), "1 waiting on you.");
        window.click("code-cockpit-head", cx);
        frames(window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_held_answer_and_its_cancel_are_on_screen_in_a_small_window_and_large_text(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Pixels, size};
    for (width, height, scale) in [
        (640_u32, 420_u32, 100_u16),
        (640, 420, 200),
        (2560, 1440, 100),
    ] {
        let at = format!("at {width}x{height}, {scale}%");
        let (shell, window, commands) =
            desk_of(cx, size(Pixels::from(width), Pixels::from(height)), scale);
        cx.update_window(window.into(), |_, window, cx| {
            happen(&shell, &asks("one", "c1"), cx);
            happen(&shell, &asks("two", "c2"), cx);
            // Files, so a rail under the card has something to push down with.
            let edits: Vec<CodeEvent> = (0..7)
                .map(|n| {
                    changes(
                        "two",
                        &format!("d{n}"),
                        CallState::Done,
                        &format!("src/bed-{n}.ts"),
                    )
                })
                .collect();
            happen(&shell, &edits, cx);
            open_cockpit(&shell, window, cx);
            hold_allow(&shell, window, cx);
            frames(window, cx);
            frames(window, cx);
            assert_eq!(front(&shell, cx).as_deref(), Some("two"));
            // Nothing is scrolled by hand: the line is there for five seconds.
            let page = window.find("code-cockpit").bounds();
            let floor = page.bottom().min(Pixels::from(height));
            let line = window.find("code-cockpit-hold").bounds();
            for part in ["code-cockpit-cancel", "code-cockpit-send-now"] {
                let bounds = window.find(part).bounds();
                assert!(
                    bounds.left() >= page.left() && bounds.right() <= page.right(),
                    "{part} is inside the page {at}: {bounds:?} in {page:?}"
                );
                assert!(
                    bounds.top() >= page.top() && bounds.bottom() <= floor,
                    "{part} is on screen without scrolling {at}: {bounds:?} in {page:?}"
                );
                assert!(
                    bounds.top() >= line.top() && bounds.bottom() <= line.bottom(),
                    "{part} is part of the line {at}: {bounds:?} in {line:?}"
                );
            }
            assert!(
                line.left() >= page.left() && line.right() <= page.right(),
                "the line is inside the page {at}: {line:?} in {page:?}"
            );
            // Straight under the card; where the files have no room beside the
            // card they come after it, not before.
            let card = window.find("code-cockpit-card").bounds();
            let rail = window.find("code-cockpit-rail").bounds();
            assert!(line.top() >= card.bottom(), "{at}: {line:?} under {card:?}");
            if rail.left() < card.right() {
                assert!(
                    rail.top() >= line.bottom(),
                    "the files are under the held answer {at}: {rail:?} and {line:?}"
                );
            }
            window.click("code-cockpit-cancel", cx);
            frames(window, cx);
            assert!(window.try_find("code-cockpit-hold").is_none());
            assert_eq!(held(&shell, cx), None);
            assert_eq!(front(&shell, cx).as_deref(), Some("one"), "{at}");
            assert_eq!(sent(&commands), Vec::new());
        })
        .expect("the window is open");
    }
}
