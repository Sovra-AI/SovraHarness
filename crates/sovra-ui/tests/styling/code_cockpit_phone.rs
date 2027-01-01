//! **Open** on a paired phone while the computer shows the Cockpit: the session
//! comes in front as its conversation, which is what a phone reads, unless the
//! person at the computer is in the middle of something of their own.
//!
//! The same for an answer that is still held is tested beside the reducer's
//! clock (`cockpit/start_tests.rs` in the crate): holding one here would need
//! the moment after the screen moved to pass in real time.

use super::*;

/// What the runtime tells the window when a phone opens `session`.
fn phone_opens(desk: &Desk, session: CodeSessionSummary, cx: &mut TestAppContext) {
    desk.deliver(
        CodeEvent::OpenedByPhone {
            session_id: session.id.clone(),
        },
        cx,
    );
    desk.deliver(CodeEvent::Opened(session), cx);
}

fn guide() -> CodeSessionSummary {
    numbered(5, "five", "Update the guide", None)
}

#[gpui_kit::test]
fn a_phone_open_leaves_the_cockpit_for_the_conversation(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, _| {
            assert!(window.try_find("code-cockpit").is_some(), "{at:?}");
        });
        phone_opens(&desk, guide(), cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("code-cockpit").is_none(),
                "the computer shows what the phone opened at {at:?}"
            );
            assert!(window.try_find("code-composer").is_some(), "{at:?}");
        });
    }
}

#[gpui_kit::test]
fn a_phone_open_waits_while_words_are_typed(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            reveal(window, "code-cockpit", "code-cockpit-draft", cx);
            window.click("code-cockpit-draft", cx);
            window.render_frame(cx);
            window.input("half a thought", cx);
            window.render_frame(cx);
        });
        phone_opens(&desk, guide(), cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("code-cockpit").is_some(),
                "words being typed are the person's own at {at:?}"
            );
            assert!(in_front(window, "one"), "{at:?}");
        });
    }
}
