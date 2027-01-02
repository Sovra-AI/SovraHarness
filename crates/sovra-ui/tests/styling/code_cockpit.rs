//! The Cockpit: a page of Code that lists every session of the project in one row
//! and puts the one that has waited longest for the person in front.

use super::*;

/// The focus band and the decision card of the session in front.
#[path = "code_cockpit_card.rs"]
mod card;

/// The band and the card as the chosen drawing has them.
#[path = "code_cockpit_focus_card.rs"]
mod focus_card;

/// The rail, the conversation, the held answer's line and the calm screen.
#[path = "code_cockpit_below.rs"]
mod below;

/// The whole page in the smallest window, on a wide monitor and at double text
/// size.
#[path = "code_cockpit_sizes.rs"]
mod sizes;

/// A phone's Open while the computer shows the Cockpit.
#[path = "code_cockpit_phone.rs"]
mod phone;

/// The title row and the presence bar as the chosen drawing has them.
#[path = "code_cockpit_title_presence.rs"]
mod title_presence;

/// The message box as one pill, the start pill and the page's one column.
#[path = "code_cockpit_box_frame.rs"]
mod box_frame;

/// The rail and the calm screen as the chosen drawing has them.
#[path = "code_cockpit_rail_calm.rs"]
mod rail_calm;

const RECIPES: &str = "/projects/recipes";
const COPY: &str = "/projects/garden-photo-page";

/// Six sessions in the garden: two need the person, one is stuck, one finished
/// in its own copy and two are working.
fn six_sessions() -> [CodeSessionSummary; 6] {
    [
        numbered(1, "one", "Fix the login page", Some("claude")),
        numbered(2, "two", "Write the tests", Some("codex")),
        numbered(3, "three", "Tidy the styles", Some("grok")),
        CodeSessionSummary {
            folder: COPY.into(),
            worktree_root: Some(COPY.into()),
            project: Some(PROJECT.into()),
            surface: sovra_core::code::Surface::Transcript,
            ..numbered(4, "four", "Add a photo page", Some("claude"))
        },
        numbered(5, "five", "Update the guide", None),
        numbered(6, "six", "Sort the seeds", None),
    ]
}

fn ends(desk: &Desk, id: &str, error: Option<&str>, cx: &mut TestAppContext) {
    desk.deliver(
        CodeEvent::TurnEnded {
            session_id: id.into(),
            error: error.map(Into::into),
            undoable: false,
        },
        cx,
    );
}

/// The six at work, with Code still on the conversation it opens on.
fn six(cx: &mut TestAppContext, at: (f32, f32, u16)) -> (Desk, gpui_kit::Entity<Shell>) {
    let (desk, shell) = desk_and_shell(cx, at, &six_sessions());
    for id in ["one", "two", "three", "four", "five", "six"] {
        desk.starts(id, cx);
    }
    desk.asks("one", step("c1", "Run the tests: npm test"), cx);
    desk.asks("three", step("c3", "Run the linter: npm run lint"), cx);
    ends(&desk, "two", Some("The tests could not start."), cx);
    ends(&desk, "four", None, cx);
    desk.drain();
    (desk, shell)
}

/// The same with the Cockpit open from its tab.
fn cockpit(cx: &mut TestAppContext, at: (f32, f32, u16)) -> Desk {
    let (desk, _) = six(cx, at);
    desk.draw(cx, open_cockpit);
    desk
}

fn open_cockpit(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    window.click("code-cockpit-open", cx);
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

fn seat(id: &str) -> String {
    format!("code-cockpit-seat-{id}")
}

fn label(window: &gpui_kit::Window, id: impl Into<gpui_kit::ElementId>) -> String {
    window.find(id).label().unwrap_or_default().to_owned()
}

/// Whether this seat is the one in front.
fn in_front(window: &gpui_kit::Window, id: &str) -> bool {
    label(window, seat(id)).starts_with("Showing ")
}

/// Brings a seat into the row's view, as scrolling the row would.
fn see_seat(window: &mut gpui_kit::Window, id: &str, cx: &mut gpui_kit::App) {
    // In a low window the page is one scroll, and the row of seats may have
    // gone off its top: it is brought back before it is scrolled sideways.
    reveal(window, "code-cockpit", "code-cockpit-presence", cx);
    reveal_across(window, "code-cockpit-presence", seat(id), cx);
}

/// Scrolls `pane` sideways until `id` is inside it.
fn reveal_across(
    window: &mut gpui_kit::Window,
    pane: &'static str,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    let id: gpui_kit::ElementId = id.into();
    for _ in 0..200 {
        window.render_frame(cx);
        let room = window.find(pane).bounds();
        let target = window.find(id.clone()).bounds();
        if target.left() < room.left() - px(1.) {
            window.scroll(
                pane,
                gpui_kit::ScrollDelta::Pixels(point(px(40.), px(0.))),
                cx,
            );
        } else if target.right() > room.right() + px(1.) {
            window.scroll(
                pane,
                gpui_kit::ScrollDelta::Pixels(point(px(-40.), px(0.))),
                cx,
            );
        } else {
            return;
        }
    }
    panic!("{id:?} never came into {pane}");
}

fn none_sent(desk: &Desk, what: &str) {
    let sent: Vec<CodeCommand> = desk
        .drain()
        .into_iter()
        .filter_map(|command| match command {
            // What the page asks for by itself to show the session in front.
            Command::Code(
                CodeCommand::Peek { .. }
                | CodeCommand::GitRefresh { .. }
                | CodeCommand::ListFolder { .. }
                | CodeCommand::CheckEngines,
            ) => None,
            Command::Code(command) => Some(command),
            _ => None,
        })
        .collect();
    assert!(sent.is_empty(), "{what}: {sent:?}");
}

#[gpui_kit::test]
fn cockpit_opens_from_its_tab_and_shows_the_longest_waiting(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (desk, _) = six(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, |window, cx| {
                assert_eq!(
                    label(window, "code-cockpit-open"),
                    "Cockpit: 4 sessions wait for you",
                    "{at:?}"
                );
                open_cockpit(window, cx);
                assert_eq!(
                    window.find("code-cockpit").label(),
                    Some("Cockpit"),
                    "{at:?}"
                );
                see_seat(window, "one", cx);
                assert!(
                    in_front(window, "one"),
                    "the first request is in front at {at:?}: {}",
                    label(window, seat("one"))
                );
                assert_eq!(
                    label(window, "code-cockpit-said"),
                    "Now showing #1 Claude.",
                    "{at:?}"
                );
                assert_eq!(
                    label(window, "code-cockpit-project"),
                    "Cockpit: garden",
                    "{at:?}"
                );
            });
            // Coming in front is not opening: nothing is reordered or marked read.
            none_sent(&desk, &format!("opening the Cockpit at {at:?}"));
        }
    }
}

#[gpui_kit::test]
fn code_still_opens_on_the_conversation(cx: &mut TestAppContext) {
    for at in SIZES {
        let (desk, _) = six(cx, at);
        desk.draw(cx, |window, _| {
            assert!(window.try_find("code-cockpit").is_none(), "{at:?}");
            assert!(window.try_find("code-cockpit-open").is_some(), "{at:?}");
            assert!(
                window.try_find("code-workspace-scroll").is_some(),
                "the conversation is the page Code opens on at {at:?}"
            );
        });
    }
}

/// The tabs of the top bar share its first row and stay inside the page.
fn tabs_in_a_row(window: &gpui_kit::Window, ids: &[&'static str], what: &str) {
    let wide = window.find("code-workspace").bounds();
    let first = window.find("code-toggle-sessions").bounds();
    for id in ids {
        let tab = window.find(*id).bounds();
        assert!(
            (tab.center().y - first.center().y).abs() <= px(1.),
            "{id} is on the first row {what}: {tab:?} vs {first:?}"
        );
        assert!(
            tab.left() >= wide.left() - px(1.) && tab.right() <= wide.right() + px(1.),
            "{id} is inside the page {what}: {tab:?} in {wide:?}"
        );
    }
    let cockpit = window.find("code-cockpit-open").bounds();
    let sessions = window.find("code-agents-open").bounds();
    assert!(
        cockpit.right() <= sessions.left() + px(1.),
        "the Cockpit comes before Sessions {what}"
    );
}

#[gpui_kit::test]
fn top_bar_keeps_one_row_with_the_cockpit_tab(cx: &mut TestAppContext) {
    const TABS: [&str; 4] = [
        "code-cockpit-open",
        "code-agents-open",
        "code-git-map",
        "code-terminal-tab",
    ];
    for at in SIZES {
        // Over an open conversation, whose own buttons share the row in a narrow
        // window: nine of them where there were eight.
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            let mut tabs = TABS.to_vec();
            if at.0 < 700. {
                tabs.extend(["code-toggle-files", "code-project-path", "code-more"]);
            }
            tabs_in_a_row(window, &tabs, &format!("over a conversation at {at:?}"));
            open_cockpit(window, cx);
            tabs_in_a_row(window, &TABS, &format!("on the Cockpit at {at:?}"));
        });
        // With sessions waiting the tab carries their count.
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, _| {
            tabs_in_a_row(window, &TABS, &format!("with sessions waiting at {at:?}"));
        });
    }
}

#[gpui_kit::test]
fn the_skills_page_opens_the_cockpit(cx: &mut TestAppContext) {
    let skill = sovra_core::skills::builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "cockpit")
        .expect("the skill is in the catalogue");
    for action in ["skill-use", "skill-try-example"] {
        let (desk, shell) = six(cx, SIZES[2]);
        let mut pressed = false;
        desk.draw(cx, |window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            window.click("skill-search", cx);
            window.input("session needs you", cx);
            window.render_frame(cx);
            let index = super::super::skills_example::card_index(window, &skill);
            // A card whose example is its shortcut alone has the one button.
            if window.try_find((action, index)).is_none() {
                return;
            }
            pressed = true;
            window.click((action, index), cx);
            window.render_frame(cx);
            // From chat the shortcut shows its card first; its button opens the page.
            if shell.read(cx).workspace().active_tab == NavTab::Chat {
                shell.update(cx, |shell, cx| {
                    shell.submit_composer(window, cx);
                });
                window.render_frame(cx);
                assert!(window.find("chat-skill-help").visible(), "{action}");
                assert_eq!(label(window, "help-open-action"), "Open the Cockpit");
                window.click("help-open-action", cx);
            }
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert_eq!(
                shell.read(cx).workspace().active_tab,
                NavTab::Code,
                "{action}"
            );
            assert!(window.try_find("code-cockpit").is_some(), "{action}");
            assert!(in_front(window, "one"), "{action}");
        });
        assert!(
            pressed || action != "skill-use",
            "Try in chat is on every card"
        );
    }
}

#[gpui_kit::test]
fn slash_cockpit_opens_the_cockpit(cx: &mut TestAppContext) {
    // Typed in chat: its card says what it does, and the card's button opens it.
    let (desk, shell) = six(cx, SIZES[1]);
    desk.draw(cx, |window, cx| {
        shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Chat, cx);
            shell.fill_composer_draft("/cockpit", window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-open-action", cx);
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Code);
        assert!(window.try_find("code-cockpit").is_some());
        assert!(in_front(window, "one"));
    });
    // Typed in Code's own message box it opens at once, and is not a message.
    let desk = super::desk(cx, SIZES[1]);
    desk.draw(cx, |window, cx| {
        window.click("code-draft", cx);
        window.input("/cockpit", cx);
        window.press("enter", cx);
    });
    // The action runs once the key has been dealt with.
    desk.draw(cx, |window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert!(window.try_find("code-cockpit").is_some());
        assert!(window.try_find("code-cockpit-all-clear").is_some());
    });
    assert!(
        !desk.drain().iter().any(|command| matches!(
            command,
            Command::Code(
                CodeCommand::Send { .. } | CodeCommand::Queue { .. } | CodeCommand::RunSlash { .. }
            )
        )),
        "/cockpit is not said to the helper"
    );
}

#[gpui_kit::test]
fn presence_lists_every_session_of_the_project_in_number_order(cx: &mut TestAppContext) {
    for at in SIZES {
        let (desk, _) = desk_and_shell(
            cx,
            at,
            &[
                numbered(1, "one", "Fix the login page", Some("claude")),
                numbered(2, "two", "Write the tests", Some("codex")),
                CodeSessionSummary {
                    folder: RECIPES.into(),
                    ..numbered(3, "soup", "Add a soup page", Some("claude"))
                },
                numbered(4, "four", "Update the guide", None),
            ],
        );
        // The last one asks first: seats keep their numbers' order all the same.
        desk.starts("four", cx);
        desk.asks("four", step("c4", "Run the tests: npm test"), cx);
        desk.starts("soup", cx);
        desk.asks("soup", step("s1", "Run the oven: make bake"), cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            open_cockpit(window, cx);
            assert_eq!(
                window.find("code-cockpit-presence").label(),
                Some("Sessions of this project"),
                "{at:?}"
            );
            let lefts: Vec<_> = ["one", "two", "four"]
                .into_iter()
                .map(|id| window.find(seat(id)).bounds().left())
                .collect();
            assert!(
                lefts.is_sorted_by(|a, b| a < b),
                "number order at {at:?}: {lefts:?}"
            );
            assert!(
                window.try_find(seat("soup")).is_none(),
                "another project's session has no seat at {at:?}"
            );
            assert!(in_front(window, "four"), "{at:?}");
            let one = label(window, seat("one"));
            assert!(
                one.starts_with("Show #1 Claude in project folder, named Fix the login page."),
                "{at:?}: {one}"
            );
            let four = label(window, seat("four"));
            assert_eq!(
                four,
                "Showing #4 Sovra in project folder, named Update the guide. Needs you. Asks to run the tests: npm test",
                "{at:?}"
            );
            // The row is the page's width and no seat is cut by its edge once
            // scrolled to.
            let page = window.find("code-cockpit").bounds();
            let row = window.find("code-cockpit-presence").bounds();
            assert!(
                (row.size.width - page.size.width).abs() <= px(1.),
                "the row spans the page at {at:?}: {row:?} in {page:?}"
            );
            for id in ["one", "two", "four"] {
                see_seat(window, id, cx);
            }
            assert_eq!(
                label(window, "code-cockpit-elsewhere"),
                "1 needs you in another project. Show every project's sessions",
                "{at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn a_seat_click_shows_that_session(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            see_seat(window, "one", cx);
            assert!(in_front(window, "one"), "{at:?}");
            // A session that does not wait can be looked at too.
            see_seat(window, "five", cx);
            window.click(seat("five"), cx);
            window.render_frame(cx);
            assert!(in_front(window, "five"), "{at:?}");
            assert_eq!(
                label(window, "code-cockpit-said"),
                "Now showing #5 Sovra.",
                "{at:?}"
            );
            see_seat(window, "one", cx);
            assert!(!in_front(window, "one"), "{at:?}");
            // Every count goes to the first session that waits for that reason.
            if window.try_find("code-cockpit-count-stuck").is_some() {
                assert_eq!(
                    label(window, "code-cockpit-count-request"),
                    "2 sessions need you. Show the first"
                );
                assert_eq!(
                    label(window, "code-cockpit-count-ready"),
                    "1 session is ready to review. Show the first"
                );
                assert!(window.try_find("code-cockpit-count-failing").is_none());
                window.click("code-cockpit-count-stuck", cx);
                window.render_frame(cx);
                see_seat(window, "two", cx);
                assert!(in_front(window, "two"), "{at:?}");
            } else {
                assert_eq!(
                    label(window, "code-cockpit-counts"),
                    "4 sessions need you. Show the first",
                    "a narrow page folds the counts into one at {at:?}"
                );
            }
            window.click("code-cockpit-all", cx);
            window.render_frame(cx);
            for id in ["one", "two", "five"] {
                see_seat(window, id, cx);
                assert!(!in_front(window, id), "All sessions at {at:?}");
            }
            assert_eq!(label(window, "code-cockpit-said"), "Showing all sessions.");
        });
        // Looking is not answering, opening or marking as read.
        none_sent(&desk, &format!("picking seats at {at:?}"));
    }
}

#[gpui_kit::test]
fn the_title_says_all_clear_and_starts_a_session(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            assert_eq!(label(window, "code-cockpit-open"), "Cockpit", "{at:?}");
            open_cockpit(window, cx);
            assert_eq!(
                label(window, "code-cockpit-all-clear"),
                "All clear: no session needs you",
                "{at:?}"
            );
            for id in ["one", "two"] {
                see_seat(window, id, cx);
                assert!(!in_front(window, id), "nothing waits at {at:?}");
            }
            assert!(
                window.try_find("code-new-agent-open").is_none(),
                "the page has its own New session at {at:?}"
            );
            let title = window.find("code-cockpit-title").bounds();
            let new = window.find("code-cockpit-new").bounds();
            assert!(
                new.right() <= title.right() + px(1.) && new.left() >= title.left() - px(1.),
                "{at:?}: {new:?} in {title:?}"
            );
            window.click("code-cockpit-new", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(window.try_find("code-cockpit").is_none(), "{at:?}");
            assert!(window.try_find("code-new-agent-title").is_some(), "{at:?}");
        });
    }
}

#[gpui_kit::test]
fn a_terminal_session_that_needs_input_is_named_in_the_title(cx: &mut TestAppContext) {
    use sovra_core::code::terminal_agents::{Agent, Approval, Provider, Snapshot};
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, _| {
            assert!(window.try_find("code-cockpit-outside").is_none(), "{at:?}");
        });
        desk.deliver(
            CodeEvent::TerminalAgents(std::sync::Arc::new(Snapshot {
                agents: vec![Agent {
                    id: "claude-42".into(),
                    pid: 42,
                    provider: Provider::Claude,
                    project: PROJECT.into(),
                    folder: PROJECT.into(),
                    connected: true,
                    approvals: vec![Approval {
                        id: "step-1".into(),
                        tool: "Bash".into(),
                        detail: "cargo test".into(),
                    }],
                    ..Agent::default()
                }],
                ..Snapshot::default()
            })),
            cx,
        );
        desk.drain();
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert_eq!(
                label(window, "code-cockpit-outside"),
                "1 session run outside Sovra needs you",
                "{at:?}"
            );
            assert!(
                window.try_find(seat("claude-42")).is_none(),
                "it has no seat at {at:?}"
            );
            reveal(window, "code-cockpit", "code-cockpit-outside-manage", cx);
            let page = window.find("code-cockpit").bounds();
            let manage = window.find("code-cockpit-outside-manage").bounds();
            assert!(
                manage.right() <= page.right() + px(1.),
                "{at:?}: {manage:?} in {page:?}"
            );
            window.click("code-cockpit-outside-manage", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(
                window.try_find("code-agents-title").is_some(),
                "Manage sessions opens Sessions at {at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn a_long_project_and_branch_stay_inside_the_title(cx: &mut TestAppContext) {
    const LONG: &str = "/projects/the-community-garden-planting-calendar-and-seed-swap-website";
    let long = |number, id: &str, title: &str| CodeSessionSummary {
        folder: LONG.into(),
        ..numbered(number, id, title, Some("claude"))
    };
    for at in SIZES {
        let (desk, _) = desk_and_shell(
            cx,
            at,
            &[
                long(1, "one", "Fix the login page"),
                long(2, "two", "Write the tests"),
            ],
        );
        desk.deliver(
            CodeEvent::Git {
                session_id: "one".into(),
                status: Some(sovra_core::code::GitStatus {
                    branch: Some(
                        "feat/a-very-long-ticket-description-for-the-login-page-rework".into(),
                    ),
                    ..Default::default()
                }),
            },
            cx,
        );
        desk.starts("one", cx);
        desk.asks("one", step("c1", "Run the tests: npm test"), cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            open_cockpit(window, cx);
            assert_eq!(
                label(window, "code-cockpit-branch"),
                "Branch feat/a-very-long-ticket-description-for-the-login-page-rework",
                "{at:?}"
            );
            let title = window.find("code-cockpit-title").bounds();
            let page = window.find("code-cockpit").bounds();
            assert!(
                title.right() <= page.right() + px(1.),
                "the row is no wider than the page at {at:?}: {title:?} in {page:?}"
            );
            for id in [
                "code-cockpit-project",
                "code-cockpit-branch",
                "code-cockpit-all",
                "code-cockpit-new",
            ] {
                let part = window.find(id).bounds();
                assert!(
                    part.left() >= title.left() - px(1.) && part.right() <= title.right() + px(1.),
                    "{id} stays inside the title at {at:?}: {part:?} in {title:?}"
                );
            }
            let project = window.find("code-cockpit-project").bounds();
            let branch = window.find("code-cockpit-branch").bounds();
            assert!(
                project.size.width >= branch.size.width - px(1.),
                "the branch leaves the project's name its room at {at:?}: {project:?}, {branch:?}"
            );
            assert!(
                branch.left() >= project.right() - px(1.),
                "one beside the other at {at:?}: {project:?}, {branch:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn a_narrow_page_still_shows_how_many_wait_elsewhere(cx: &mut TestAppContext) {
    for at in [SIZES[0], SIZES[3]] {
        let (desk, _) = desk_and_shell(
            cx,
            at,
            &[
                numbered(1, "one", "Fix the login page", Some("claude")),
                CodeSessionSummary {
                    folder: RECIPES.into(),
                    ..numbered(2, "soup", "Add a soup page", Some("claude"))
                },
            ],
        );
        desk.starts("soup", cx);
        desk.asks("soup", step("s1", "Run the oven: make bake"), cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            open_cockpit(window, cx);
            assert_eq!(
                label(window, "code-cockpit-elsewhere"),
                "1 needs you in another project. Show every project's sessions",
                "{at:?}"
            );
            // All sessions is a bare icon at this width. This one carries its
            // number beside the icon, so it is the wider of the two.
            let bare = window.find("code-cockpit-all").bounds();
            let counted = window.find("code-cockpit-elsewhere").bounds();
            assert!(
                counted.size.width > bare.size.width + px(2.),
                "the count is drawn at {at:?}: {counted:?} against {bare:?}"
            );
            let title = window.find("code-cockpit-title").bounds();
            assert!(
                counted.right() <= title.right() + px(1.),
                "{at:?}: {counted:?} in {title:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn the_row_of_seats_keeps_its_place_when_something_else_changes(cx: &mut TestAppContext) {
    let desk = cockpit(cx, SIZES[0]);
    let before = desk.draw(cx, |window, cx| {
        assert!(in_front(window, "one"));
        // The person scrolls the row to its end.
        see_seat(window, "six", cx);
        window.find(seat("six")).bounds().left()
    });
    // A session that is not in front asks: one line, and the row stays.
    desk.asks("five", step("c5", "Run the build: npm run build"), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(in_front(window, "one"), "the front did not move");
        let after = window.find(seat("six")).bounds().left();
        assert!(
            (after - before).abs() <= px(1.),
            "the row stayed where it was scrolled to: {before:?} then {after:?}"
        );
    });
}

#[gpui_kit::test]
fn an_error_shows_on_the_cockpit(cx: &mut TestAppContext) {
    for at in [SIZES[0], SIZES[1]] {
        let desk = cockpit(cx, at);
        desk.deliver(CodeEvent::Error("The folder could not be read.".into()), cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-cockpit").is_some(), "{at:?}");
            assert_eq!(
                label(window, "code-error"),
                "The folder could not be read.",
                "{at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn another_program_is_a_conversation_in_the_cockpit(cx: &mut TestAppContext) {
    let desk = cockpit(cx, SIZES[1]);
    desk.draw(cx, |window, _| {
        assert!(in_front(window, "one"), "a session Claude runs");
        assert!(
            window.try_find("code-console").is_none() && window.try_find("code-terminal").is_none(),
            "no terminal screen on the Cockpit"
        );
    });
    assert!(
        !desk.drain().iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::ConsoleOpen { .. } | CodeCommand::Resume { .. })
        )),
        "the Cockpit starts no console and opens nothing"
    );
}
