//! A long Skills-page example stays inside its card.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Pixels, ScrollDelta, TestAppContext, Window, point, px, size,
};
use sovra_core::NavTab;
use sovra_core::models::InterfaceScale;
use sovra_core::skills::{Skill, SkillKind, builtin_skills};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

#[gpui_kit::test]
fn skill_examples_stay_inside_their_cards(cx: &mut TestAppContext) {
    let skills = builtin_skills();
    let long = skills
        .iter()
        .max_by_key(|skill| skill.friendly_card_copy().example_display.len())
        .unwrap();
    let short = skills
        .iter()
        .min_by_key(|skill| skill.friendly_card_copy().example_display.len())
        .unwrap();
    let procedure = skills
        .iter()
        .filter(|skill| matches!(skill.kind, SkillKind::Procedure))
        .max_by_key(|skill| skill.friendly_card_copy().example_display.len())
        .unwrap();
    let web_address = skills
        .iter()
        .find(|skill| {
            skill
                .friendly_card_copy()
                .example_display
                .contains("https://")
        })
        .unwrap();
    let greenhouse = skills
        .iter()
        .find(|skill| {
            skill
                .friendly_card_copy()
                .example_display
                .contains("greenhouse")
        })
        .unwrap();

    for (width, height, scale) in [(640., 420., 100u16), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, _commands, _events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            let mut shell_entity = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                shell_entity = Some(shell.clone());
                Root::new(shell, window, cx)
            });
            let shell = shell_entity.unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
                for _ in 0..4 {
                    window.render_frame(cx);
                }
                let where_ = format!("{width}×{height} at {scale}% {mode:?}");
                let tip = window.find("skills-tip");
                let tip = tip.label().unwrap_or_default();
                assert!(tip.contains('/'), "skills tip dropped the shortcut: {tip}");
                assert!(window.try_find("skills-slash-pill-1").is_some());
                let long_bounds = assert_example_inside(window, long, &where_, cx);
                let short_bounds = assert_example_inside(window, short, &where_, cx);
                assert!(
                    long_bounds.size.height > short_bounds.size.height * 2.,
                    "the long example should wrap onto more lines than the short one at {where_}: {long_bounds:?} vs {short_bounds:?}"
                );
                let procedure_bounds = assert_example_inside(window, procedure, &where_, cx);
                let procedure_index = card_index(window, procedure);
                let try_chat = window.find(("skill-use", procedure_index));
                let try_label = try_chat.label().unwrap_or_default();
                assert!(
                    try_label.contains("Try in chat"),
                    "procedure card should offer Try in chat at {where_}: {try_label}"
                );
                assert!(
                    procedure_bounds.bottom() <= try_chat.bounds().top() + px(1.),
                    "example covers Try in chat at {where_}"
                );
                let greenhouse_bounds = assert_example_inside(window, greenhouse, &where_, cx);
                if width <= 640. {
                    let line = window.rem_size() * 0.75 * 1.5;
                    assert!(
                        greenhouse_bounds.size.height > line * 1.4,
                        "folder example stayed one line and runs past the card at {where_}: {greenhouse_bounds:?} line {line:?}"
                    );
                }
                assert_example_inside(window, web_address, &where_, cx);
                let address_index = card_index(window, web_address);
                assert!(
                    window
                        .try_find(format!("skill-example-{address_index}-slash-pill-1"))
                        .is_none(),
                    "a web address in the example was drawn as a book pill at {where_}"
                );
                window.remove_window();
            })
            .unwrap();
        }
    }
}

/// Goes through the Skills page from its top until `look` finds something. Only the cards
/// near what is on screen are drawn.
pub(super) fn look_through<T>(
    window: &mut Window,
    cx: &mut App,
    mut look: impl FnMut(&Window) -> Option<T>,
) -> Option<T> {
    let page = "sovra-skills-view";
    let wheel = |window: &mut Window, by: Pixels, cx: &mut App| {
        window.scroll(page, ScrollDelta::Pixels(point(px(0.), by)), cx);
        window.render_frame(cx);
        window.find("skills-column").bounds().top()
    };
    let mut top = wheel(window, px(1_000_000.), cx);
    loop {
        if let Some(found) = look(window) {
            return Some(found);
        }
        let step = window.find(page).bounds().size.height;
        let next = wheel(window, -step, cx);
        if next == top {
            return None;
        }
        top = next;
    }
}

fn assert_example_inside(
    window: &mut Window,
    skill: &Skill,
    where_: &str,
    cx: &mut App,
) -> Bounds<Pixels> {
    let copy = skill.friendly_card_copy();
    let index = look_through(window, cx, |window| find_card(window, skill))
        .unwrap_or_else(|| panic!("missing card {} at {where_}", copy.friendly_title));
    let card = window.find(("skill-card", index));
    let card_text = window.find(("skill-card-text", index));
    let label = card_text.label().unwrap_or_default();
    assert!(
        label.contains(copy.example_display.as_str()),
        "card name dropped the example at {where_}: {label}"
    );
    let example = window.find(("skill-example", index)).bounds();
    let card_bounds = card.bounds();
    assert!(
        example.left() >= card_bounds.left() - px(1.)
            && example.right() <= card_bounds.right() + px(1.),
        "example runs past the card at {where_}: example {example:?} card {card_bounds:?}"
    );
    let action = window.find(("skill-use", index));
    let action_label = action.label().unwrap_or_default();
    assert!(
        action_label.contains("Try in chat"),
        "missing card action at {where_}: {action_label}"
    );
    assert!(
        example.bottom() <= action.bounds().top() + px(1.),
        "example covers {action_label} at {where_}: example {example:?} action {:?}",
        action.bounds()
    );
    if let Some(try_example) = window.try_find(("skill-try-example", index)) {
        let try_label = try_example.label().unwrap_or_default();
        assert!(
            try_label.contains("Try the example"),
            "unexpected example button at {where_}: {try_label}"
        );
        assert!(
            example.bottom() <= try_example.bounds().top() + px(1.),
            "example covers Try the example at {where_}: example {example:?} button {:?}",
            try_example.bounds()
        );
    }
    example
}

pub(super) fn card_index(window: &Window, skill: &Skill) -> usize {
    find_card(window, skill)
        .unwrap_or_else(|| panic!("missing card {}", skill.friendly_card_copy().friendly_title))
}

fn find_card(window: &Window, skill: &Skill) -> Option<usize> {
    let copy = skill.friendly_card_copy();
    (0..160).find(|&index| {
        window
            .try_find(("skill-card-text", index))
            .is_some_and(|card| {
                card.label().is_some_and(|label| {
                    label.contains(copy.friendly_title.as_str())
                        && label.contains(copy.example_display.as_str())
                })
            })
    })
}

#[gpui_kit::test]
fn selected_skill_pill_fits_the_composer_at_every_test_size(cx: &mut TestAppContext) {
    let (client, _, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                shell.update(cx, |shell, cx| {
                    shell.fill_composer_draft("/training ", window, cx);
                });
                window.render_frame(cx);
                let pill = window.find("composer-skill-pill").bounds();
                let input = window.find("chat-composer-input").bounds();
                assert!(pill.size.width > px(0.) && pill.size.height > px(0.));
                assert!(
                    pill.left() >= input.left() && pill.right() <= input.right() + px(1.),
                    "{mode:?} at {scale}%: {pill:?} in {input:?}"
                );
                assert!(pill.top() >= input.top() && pill.bottom() <= input.bottom() + px(1.));
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn the_raspberry_pi_skill_opens_its_board_choice_on_plugins(cx: &mut TestAppContext) {
    let (client, _, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let skill = builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "raspberry-pi")
        .expect("the Raspberry Pi skill");
    let mut shell = None;
    let window = cx.open_window(size(px(2560.), px(1440.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        view.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell view");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("Raspberry", cx);
        window.render_frame(cx);
        let index = card_index(window, &skill);
        window.click(("skill-use", index), cx);
        // One way to set up a board: the Pi's own choice on Plugins, not a second
        // setup under Connections.
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
    })
    .unwrap();
}

#[gpui_kit::test]
fn workspace_skill_and_shortcut_open_the_same_examples_without_granting_access(
    cx: &mut TestAppContext,
) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let skill = builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "plugins")
        .unwrap();
    let mut shell = None;
    let window = cx.open_window(size(px(2560.), px(1440.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        for shortcut in ["/workspaces", "/plugins"] {
            shell.update(cx, |shell, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.fill_composer_draft(shortcut, window, cx);
                // Bare slash commands open local help & capabilities in Chat.
                // Pressing the card's primary action opens the page.
                shell.submit_composer(window, cx);
                assert_eq!(shell.workspace().active_tab, NavTab::Chat);
            });
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            window.click("help-open-action", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
            assert!(
                window
                    .try_find(("plugin-workspace-example", 0usize))
                    .is_some()
            );
        }
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("planning boards", cx);
        window.render_frame(cx);
        for action in ["skill-use", "skill-try-example"] {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            let index = card_index(window, &skill);
            window.click((action, index), cx);
            if action == "skill-use" {
                assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
                shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
                window.render_frame(cx);
                assert!(window.find("chat-skill-help").visible());
                window.click("help-open-action", cx);
            }
            window.render_frame(cx);
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
            assert!(
                window
                    .try_find(("plugin-workspace-example", 1usize))
                    .is_some()
            );
        }
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                sovra_core::Command::Plugins(
                    sovra_core::plugins::PluginCommand::AllowCode { .. }
                        | sovra_core::plugins::PluginCommand::Workspace(_)
                )
            ))
        );
    })
    .unwrap();
}
#[gpui_kit::test]
fn local_supabase_skill_buttons_and_shortcuts_start_the_plugin(cx: &mut TestAppContext) {
    use sovra_core::{Command, plugins::PluginCommand};
    let skill = builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "start-supabase")
        .unwrap();
    for entry in [
        "skill-use",
        "skill-try-example",
        "/start-supabase",
        "/local-supabase",
    ] {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| sovra_ui::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        while commands.try_recv().is_ok() {}
        cx.update_window(window.into(), |_, window, cx| {
            if entry.starts_with('/') {
                shell.update(cx, |shell, cx| {
                    shell.fill_composer_draft(entry, window, cx);
                    shell.submit_composer(window, cx);
                });
                window.render_frame(cx);
                assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
                assert!(window.find(("agui-connector-setup-card", 0usize)).visible());
                window.click(("connector-setup-install", 0usize), cx);
                window.render_frame(cx);
                assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
                assert!(window.find(("connector-setup-progress", 0usize)).visible());
                window.click(("connector-setup-fallback", 0usize), cx);
                window.render_frame(cx);
            } else {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
                window.render_frame(cx);
                window.click("skill-search", cx);
                window.input("start-supabase", cx);
                window.render_frame(cx);
                let index = card_index(window, &skill);
                window.click((entry, index), cx);
            }
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command|
                matches!(command, Command::Plugins(PluginCommand::InstallOfficial { id })
                    if sovra_core::plugins::official_plugin(&id).is_some_and(|plugin| plugin.repository == "Sovra-AI/sovra-supabase"))));
            window.remove_window();
        }).unwrap();
    }
}

/// `/plugins <address>` adds that repository through the same Add from GitHub
/// command as the Plugins page (switched off, same checks); other words search.
#[gpui_kit::test]
fn plugins_shortcut_with_an_address_adds_it_and_other_words_search(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let address = "git@github.com:owner/housing.git";
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(&format!("/plugins {address}"), window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
    })
    .unwrap();
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(sent.iter().any(|command| matches!(
        command,
        sovra_core::Command::Plugins(sovra_core::plugins::PluginCommand::AddFromGitHub { address: sent })
            if sent == address
    )));
    assert!(!sent.iter().any(|command| matches!(
        command,
        sovra_core::Command::Plugins(sovra_core::plugins::PluginCommand::AllowCode { .. })
    )));
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Chat, cx);
            shell.fill_composer_draft("/plugins planning", window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
    })
    .unwrap();
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            sovra_core::Command::Plugins(sovra_core::plugins::PluginCommand::AddFromGitHub { .. })
        ))
    );
}

#[gpui_kit::test]
fn report_bug_shortcut_opens_a_panel_that_fits_the_window(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let report = sovra_core::bug_reports::CrashReport::new(
            "0.35.3",
            "linux",
            "x86_64",
            "crates/sovra-ui/src/shell.rs",
            12,
        );
        events
            .send_blocking(sovra_core::Event::GitHub(
                sovra_core::github::GitHubEvent::BugReports(
                    sovra_core::bug_reports::BugReportState {
                        available: true,
                        banner: sovra_core::bug_reports::BugReportBanner::Review,
                        pending: Some(report),
                        ..Default::default()
                    },
                ),
            ))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("/report-bug", window, cx);
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings);
            for id in [
                "crash-report-review",
                "crash-report-discard",
                "settings-bug-reports",
                "settings-report-bug",
                "settings-copy-bug-report-link",
            ] {
                let bounds = window.find(id).bounds();
                assert!(bounds.left() >= px(0.) && bounds.right() <= px(width));
            }
            if width > 640. {
                window.click("settings-copy-bug-report-link", cx);
                assert_eq!(
                    cx.read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref(),
                    Some(sovra_core::bug_reports::BUG_FORM),
                );
            }
            window.remove_window();
        })
        .unwrap();
    }
}
