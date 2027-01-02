//! A message that somebody typed and did not send is never written over by a button.
//!
//! The buttons here fill the message box: with an example, a shortcut or the beginning of
//! a request. Some run something that has nothing to do with the box at all. Whatever they
//! do, the typed words are still there afterwards, until the person says otherwise.

use super::code_phone::{Desk, project};
use super::knowledge_profile::settle;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, ElementId, TestAppContext, px};
use sovra_core::{NavTab, code::CodeCommand, development::UiRequest, remote_control::ErrorCode};

const MINE: &str = "Dear Sam, about Friday";
const CHAT_BOX: &str = "Message Sovra";
const CODE_BOX: &str = "Describe your next code change";
const KEEP: &str = "Keep my message";
const REPLACE: &str = "Replace my message";

fn window<R>(
    desk: &Desk,
    cx: &mut TestAppContext,
    act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let result = cx
        .update_window(desk.window, |_, window, cx| {
            window.render_frame(cx);
            let result = act(window, cx);
            window.render_frame(cx);
            result
        })
        .expect("the window is open");
    settle(cx);
    result
}

fn typed(desk: &Desk, cx: &mut TestAppContext, id: &'static str, words: &str) {
    window(desk, cx, |window, cx| {
        window.click(id, cx);
        window.press("end", cx);
        window.input(words, cx);
    });
}

fn click(desk: &Desk, cx: &mut TestAppContext, id: impl Into<ElementId>) {
    window(desk, cx, |window, cx| window.click(id, cx));
}

fn held(desk: &Desk, cx: &mut TestAppContext, name: &str) -> String {
    window(desk, cx, |window, _| {
        window
            .find_by_label(name)
            .value()
            .unwrap_or_default()
            .to_owned()
    })
}

/// Whether the box asks about the typed words, in a sentence that names the new ones.
fn asks_about(desk: &mut Desk, cx: &mut TestAppContext, words: &str) -> bool {
    let view = desk.look(cx);
    let labels: Vec<&str> = view["elements"]
        .as_array()
        .expect("elements")
        .iter()
        .filter(|element| element["visible"] == true)
        .filter_map(|element| element["label"].as_str())
        .collect();
    let asked = labels
        .iter()
        .any(|label| label.starts_with("Your message is still here") && label.contains(words));
    assert_eq!(asked, labels.contains(&KEEP), "{labels:?}");
    assert_eq!(asked, labels.contains(&REPLACE), "{labels:?}");
    asked
}

/// The line that asks is one status line over the box: its two answers are
/// inside it, and it is inside the window.
fn answers_are_in_the_line(desk: &Desk, cx: &mut TestAppContext, id: &'static str) {
    window(desk, cx, |window, _| {
        let line = window.find(id).bounds();
        let wide = window.viewport_size().width;
        assert!(
            line.left() >= px(0.) && line.right() <= wide + px(1.),
            "{line:?}"
        );
        for answer in [1_usize, 2] {
            let button = window.find((id, answer)).bounds();
            assert!(
                button.left() >= line.left()
                    && button.right() <= line.right() + px(1.)
                    && button.top() >= line.top() - px(1.)
                    && button.bottom() <= line.bottom() + px(1.),
                "answer {answer}: {button:?} in {line:?}"
            );
        }
    });
}

fn show(desk: &Desk, cx: &mut TestAppContext, tab: NavTab) {
    let shell = desk.shell.clone();
    window(desk, cx, |_, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(tab, cx));
    });
}

/// What Skills calls a built-in skill.
fn title(name: &str) -> String {
    sovra_core::skills::builtin_skills()
        .iter()
        .find(|skill| skill.name == name)
        .unwrap_or_else(|| panic!("no skill /{name}"))
        .friendly_card_copy()
        .friendly_title
}

/// Finds the skill on Skills and presses one of its card's buttons.
fn on_its_card(desk: &mut Desk, cx: &mut TestAppContext, skill: &str, button: &'static str) {
    let title = title(skill);
    show(desk, cx, NavTab::Skills);
    desk.fill(cx, "Search skills", &title);
    let index = window(desk, cx, |window, _| {
        (0..12_usize)
            .find(|index| {
                window
                    .try_find(("skill-card-text", *index))
                    .and_then(|card| card.label().map(|label| label.starts_with(&title)))
                    .unwrap_or(false)
            })
            .unwrap_or_else(|| panic!("{title} is not on Skills"))
    });
    window(desk, cx, |window, cx| {
        reveal(window, (button, index), cx);
        window.click((button, index), cx);
    });
}

/// Scrolls Skills until the button is inside the page.
fn reveal(window: &mut gpui_kit::Window, button: (&'static str, usize), cx: &mut gpui_kit::App) {
    const PAGE: &str = "sovra-skills-view";
    for _ in 0..40 {
        window.render_frame(cx);
        let (at, page) = (window.find(button).bounds(), window.find(PAGE).bounds());
        if at.top() >= page.top() && at.bottom() <= page.bottom() {
            return;
        }
        let by = if at.top() < page.top() {
            page.top() - at.top()
        } else {
            page.bottom() - at.bottom()
        };
        window.scroll(
            PAGE,
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), by)),
            cx,
        );
    }
    panic!("{button:?} cannot be reached by scrolling Skills");
}

#[gpui_kit::test]
fn an_example_waits_for_an_answer(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    typed(&desk, cx, "chat-composer-input", MINE);
    on_its_card(&mut desk, cx, "table", "skill-try-example");
    assert_eq!(held(&desk, cx, CHAT_BOX), MINE);
    assert!(asks_about(&mut desk, cx, "/table"));
    answers_are_in_the_line(&desk, cx, "composer-unsent");

    // Kept: the question goes, and the person writes on where they were.
    click(&desk, cx, ("composer-unsent", 1_usize));
    assert!(!asks_about(&mut desk, cx, "/table"));
    window(&desk, cx, |window, cx| window.input(" and Sunday", cx));
    assert_eq!(held(&desk, cx, CHAT_BOX), format!("{MINE} and Sunday"));

    // Asked again and answered the other way.
    on_its_card(&mut desk, cx, "table", "skill-try-example");
    assert!(asks_about(&mut desk, cx, "/table"));
    click(&desk, cx, ("composer-unsent", 2_usize));
    assert!(held(&desk, cx, CHAT_BOX).starts_with("/table "));
    assert!(!asks_about(&mut desk, cx, "/table"));

    // A box that holds a shortcut's bare name has nothing to lose.
    let mut desk = Desk::open(cx, 1280., 900.);
    typed(&desk, cx, "chat-composer-input", "/write ");
    on_its_card(&mut desk, cx, "table", "skill-try-example");
    assert!(held(&desk, cx, CHAT_BOX).starts_with("/table "));
}

/// Writing on is an answer, too: the question goes and the words stay.
#[gpui_kit::test]
fn writing_on_answers_the_question(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    typed(&desk, cx, "chat-composer-input", MINE);
    on_its_card(&mut desk, cx, "table", "skill-try-example");
    assert!(asks_about(&mut desk, cx, "/table"));
    window(&desk, cx, |window, cx| window.input("!", cx));
    assert!(!asks_about(&mut desk, cx, "/table"));
    assert_eq!(held(&desk, cx, CHAT_BOX), format!("{MINE}!"));
}

/// Escape is an answer as well, in the box where the keyboard is and on the two buttons.
#[gpui_kit::test]
fn escape_keeps_the_message(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    typed(&desk, cx, "chat-composer-input", MINE);
    for steps_back in [0, 1] {
        on_its_card(&mut desk, cx, "table", "skill-try-example");
        assert!(asks_about(&mut desk, cx, "/table"));
        window(&desk, cx, |window, cx| {
            for _ in 0..steps_back {
                window.press("shift-tab", cx);
                window.render_frame(cx);
            }
            window.press("escape", cx);
        });
        assert!(!asks_about(&mut desk, cx, "/table"), "{steps_back}");
        assert_eq!(held(&desk, cx, CHAT_BOX), MINE);
    }
}

/// A shortcut without words of its own is for what is typed already.
#[gpui_kit::test]
fn a_shortcut_takes_the_message_along(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    typed(&desk, cx, "chat-composer-input", MINE);
    on_its_card(&mut desk, cx, "table", "skill-use");
    assert_eq!(held(&desk, cx, CHAT_BOX), format!("/table {MINE}"));

    // From the help card, which opens over the box, with another shortcut in front.
    on_its_card(&mut desk, cx, "document-author", "skill-help");
    click(&desk, cx, "help-use-skill");
    let now = held(&desk, cx, CHAT_BOX);
    assert!(now.starts_with('/') && !now.starts_with("/table"), "{now}");
    assert!(now.ends_with(&format!(" {MINE}")), "{now}");
    assert!(!asks_about(&mut desk, cx, "/"));
}

#[gpui_kit::test]
fn the_example_of_an_action_leaves_the_box_alone(cx: &mut TestAppContext) {
    for skill in ["plugins", "find-patterns", "browse-the-web"] {
        let mut desk = Desk::open(cx, 1280., 900.);
        typed(&desk, cx, "chat-composer-input", MINE);
        on_its_card(&mut desk, cx, skill, "skill-try-example");
        show(&desk, cx, NavTab::Chat);
        assert_eq!(held(&desk, cx, CHAT_BOX), MINE, "/{skill}");
    }
}

#[gpui_kit::test]
fn the_same_holds_for_the_box_on_code(cx: &mut TestAppContext) {
    const GOAL: &str = "goal";
    const HEADER: &str = "Make the header green";
    let mut desk = Desk::open(cx, 1280., 900.);
    desk.load(cx, &[project("one", "Garden site", "/tmp/garden")]);
    show(&desk, cx, NavTab::Code);
    typed(&desk, cx, "code-draft", HEADER);
    on_its_card(&mut desk, cx, GOAL, "skill-use");
    assert_eq!(held(&desk, cx, CODE_BOX), HEADER);
    assert!(asks_about(&mut desk, cx, "/goal"));
    answers_are_in_the_line(&desk, cx, "code-unsent");
    click(&desk, cx, ("code-unsent", 1_usize));
    assert!(!asks_about(&mut desk, cx, "/goal"));
    assert_eq!(held(&desk, cx, CODE_BOX), HEADER);

    // Escape says the same, and does not leave the agent.
    on_its_card(&mut desk, cx, GOAL, "skill-use");
    window(&desk, cx, |window, cx| window.press("escape", cx));
    assert!(!asks_about(&mut desk, cx, "/goal"));
    assert_eq!(held(&desk, cx, CODE_BOX), HEADER);

    // Code keeps what is in its box for the next start. While the question stands, that
    // is still the message.
    on_its_card(&mut desk, cx, GOAL, "skill-use");
    let kept: Vec<String> = desk
        .sent()
        .into_iter()
        .filter_map(|command| match command {
            CodeCommand::SaveDraft { draft, .. } => Some(draft),
            _ => None,
        })
        .collect();
    assert_eq!(kept.last().map(String::as_str), Some(HEADER), "{kept:?}");
    click(&desk, cx, ("code-unsent", 2_usize));
    assert!(held(&desk, cx, CODE_BOX).starts_with("/goal"));
    assert!(
        !desk
            .sent()
            .iter()
            .any(|command| matches!(command, CodeCommand::Send { .. })),
        "nothing was sent"
    );
}

/// Both answers leave words in the box, and a second Enter there would set a helper to work.
#[gpui_kit::test]
fn an_answer_on_code_pressed_twice_sends_nothing(cx: &mut TestAppContext) {
    const HEADER: &str = "Make the header green";
    for (answer, left) in [(1_usize, HEADER), (2, "/goal")] {
        let mut desk = Desk::open(cx, 1280., 900.);
        desk.load(cx, &[project("one", "Garden site", "/tmp/garden")]);
        show(&desk, cx, NavTab::Code);
        typed(&desk, cx, "code-draft", HEADER);
        on_its_card(&mut desk, cx, "goal", "skill-use");
        window(&desk, cx, |window, cx| {
            let mut stops = 0;
            while window.find(("code-unsent", answer)).focused() != Some(true) {
                window.press("tab", cx);
                window.render_frame(cx);
                stops += 1;
                assert!(stops < 120, "Tab does not reach answer {answer}");
            }
        });
        for _ in 0..3 {
            window(&desk, cx, |window, cx| window.press("enter", cx));
        }
        assert!(!asks_about(&mut desk, cx, "/goal"));
        let sent = desk.sent();
        assert!(
            !sent
                .iter()
                .any(|command| matches!(command, CodeCommand::Send { .. })),
            "answer {answer}: {sent:?}"
        );
        assert!(held(&desk, cx, CODE_BOX).starts_with(left), "{answer}");
    }
}

/// The answer is given at the box, so a phone hears why nothing changed.
#[gpui_kit::test]
fn a_phone_is_told_that_a_message_waits(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    typed(&desk, cx, "chat-composer-input", MINE);
    desk.press(cx, "Button", "Skills");
    desk.fill(cx, "Search skills", &title("table"));
    let view = desk.look(cx);
    let target = view["elements"]
        .as_array()
        .expect("elements")
        .iter()
        .find(|element| element["visible"] == true && element["label"] == "Try the example")
        .and_then(|element| element["target"].as_str())
        .expect("the button is on screen")
        .to_owned();
    let failure = desk
        .phone(cx, view["revision"].as_str(), UiRequest::Click { target })
        .expect_err("a message waits on the computer");
    assert_eq!(failure.code, ErrorCode::InvalidRequest);
    assert!(failure.message.contains("draft"), "{}", failure.message);
    assert_eq!(held(&desk, cx, CHAT_BOX), MINE);
    assert!(!asks_about(&mut desk, cx, "/table"));
}
