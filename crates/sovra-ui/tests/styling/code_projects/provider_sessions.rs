//! A provider leads to main sessions. Only a real family can expose helpers.
use super::*;
use sovra_core::code::terminal_agents::{Agent, Provider, Snapshot};
use std::sync::Arc;

fn tree() -> Snapshot {
    let root = Agent {
        provider: Provider::Codex,
        id: "root".into(),
        session_id: Some("abc".into()),
        project: PROJECT.into(),
        folder: PROJECT.into(),
        title: Some("Fix sign in".into()),
        branch: Some("feature/sign-in".into()),
        ..Agent::default()
    };
    let helper = Agent {
        id: "child".into(),
        session_id: Some("def".into()),
        parent_session_id: Some("abc".into()),
        is_subagent: true,
        title: Some("Check keyboards".into()),
        ..root.clone()
    };
    let nested = Agent {
        id: "grandchild".into(),
        session_id: Some("ghi".into()),
        parent_session_id: Some("def".into()),
        activity: Some("Waiting for input".into()),
        title: Some("Check shortcuts".into()),
        ..helper.clone()
    };
    Snapshot {
        agents: vec![nested, helper, root],
        ..Snapshot::default()
    }
}

#[gpui_kit::test]
fn totals_include_saved_sessions_and_the_sessions_tab_returns_to_providers(
    cx: &mut TestAppContext,
) {
    let desk = two_projects(cx, SIZES[2]);
    let mut saved = tree();
    for member in &mut saved.agents {
        member.saved = true;
        member.activity = None;
    }
    desk.deliver(CodeEvent::TerminalAgents(Arc::new(saved)), cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        assert_eq!(
            window.find("code-agents-summary").label(),
            Some("3 sessions · 2 subagents · 1 saved")
        );
        choose_provider(window, "Codex", cx);
        window.click("code-overview-filter-Saved", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-terminal-row-root").is_some());
        window.click("code-agents-open", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-provider-Claude Code").is_some());
        assert!(window.try_find("code-provider-Codex").is_some());
        assert!(window.try_find("code-terminal-row-root").is_none());
    });
}

#[gpui_kit::test]
fn browse_provider_then_main_session_then_subagent(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = two_projects(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.deliver(CodeEvent::TerminalAgents(Arc::new(tree())), cx);
            desk.drain();
            desk.draw(cx, |window, cx| {
                show_overview(window, cx);
                let provider = window.find("code-provider-Codex");
                let label = provider.label().unwrap();
                assert!(
                    label.contains("2 sessions") && label.contains("1 needs you"),
                    "{label}"
                );
                // One that waits is listed before a provider is chosen, the rest are not.
                assert!(window.try_find("code-terminal-row-root").is_some());
                assert!(window.try_find("code-overview-row-two").is_none());
                choose_provider(window, "Codex", cx);
                assert!(window.try_find("code-overview-row-one").is_none());
                assert!(window.try_find("code-overview-row-two").is_some());
                assert!(window.try_find("code-terminal-row-child").is_none());
                reveal(window, "code-agents", "code-terminal-row-root", cx);
                assert!(
                    window
                        .find("code-terminal-row-root")
                        .label()
                        .unwrap()
                        .contains("2 subagents")
                );
                window.click("code-terminal-row-root", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("code-private-session-title").label(),
                    Some("Fix sign in")
                );
                let id = "code-private-session-member-grandchild";
                reveal(window, "code-agents", id, cx);
                assert!(window.find(id).label().unwrap().contains("Check shortcuts"));
                assert!(
                    window.find(id).bounds().left()
                        >= window
                            .find("code-private-session-member-child")
                            .bounds()
                            .left()
                );
                window.click(id, cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("code-private-session-title").label(),
                    Some("Check shortcuts")
                );
                reveal(window, "code-agents", "code-session-parent", cx);
                window.click("code-session-parent", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("code-private-session-title").label(),
                    Some("Fix sign in")
                );
                reveal(window, "code-agents", "code-session-back", cx);
                window.click("code-session-back", cx);
                window.render_frame(cx);
                assert!(window.try_find("code-overview-row-one").is_none());
                reveal(window, "code-agents", "code-providers-back", cx);
                window.click("code-providers-back", cx);
                window.render_frame(cx);
                assert!(window.try_find("code-provider-Claude Code").is_some());
            });
            for id in [Some("root"), Some("grandchild"), Some("root"), None] {
                assert_eq!(
                    take(&desk.commands),
                    CodeCommand::ViewTerminalSession {
                        agent: id.map(str::to_owned)
                    }
                );
            }
        }
    }
}

#[gpui_kit::test]
fn search_finds_subagents_across_providers_and_project_changes_clear_filters(
    cx: &mut TestAppContext,
) {
    let desk = two_projects(cx, SIZES[2]);
    desk.deliver(CodeEvent::TerminalAgents(Arc::new(tree())), cx);
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        window.click("code-overview-query", cx);
        window.input("Check shortcuts", cx);
        window.render_frame(cx);
        assert!(
            window
                .find("code-terminal-row-root")
                .label()
                .unwrap()
                .contains("Check shortcuts")
        );
        window.click("code-terminal-row-root", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-private-session-title").label(),
            Some("Check shortcuts")
        );
        window.click("code-session-back", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-overview-row-two").is_none());
        window.click("code-providers-back", cx);
        window.render_frame(cx);
        choose_provider(window, "Codex", cx);
        window.click("code-overview-filter-Saved", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-overview-reset").is_some());
        window.click("code-overview-reset", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-overview-row-two").is_some());
        assert!(window.try_find("code-overview-row-one").is_none());
    });
    desk.deliver(chosen(RECIPES), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-overview-row-soup").is_some());
        assert!(window.try_find("code-terminal-row-root").is_none());
    });
}

#[gpui_kit::test]
fn managed_subagents_stay_in_their_session_and_show_their_reports(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = two_projects(cx, at);
        desk.starts("one", cx);
        let mut call = step("a-review", "Review: Check the login form");
        call.kind = CallKind::Subagent;
        call.state = CallState::Done;
        call.output = "Missing a label on Email".into();
        desk.asks("one", call, cx);
        let mut read = step("a-search", "Review: An ordinary tool");
        read.kind = CallKind::Look;
        read.state = CallState::Done;
        desk.asks("one", read, cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            let toggle = "code-session-subagents";
            reveal(window, "code-workspace-scroll", toggle, cx);
            assert!(window.find(toggle).label().unwrap().contains("1 subagent"));
            window.click(toggle, cx);
            window.render_frame(cx);
            let card = "code-session-subagent-one-a-review";
            reveal(window, "code-workspace-scroll", card, cx);
            assert!(
                window
                    .find(card)
                    .label()
                    .unwrap()
                    .contains("Check the login form")
            );
            assert!(
                window
                    .try_find("code-session-subagent-one-a-search")
                    .is_none()
            );
            window.click(card, cx);
            window.render_frame(cx);
            assert_eq!(
                window
                    .find("code-session-subagent-report-one-a-review")
                    .label(),
                Some("Missing a label on Email")
            );
            show_overview(window, cx);
            assert!(
                window
                    .find("code-provider-Claude Code")
                    .label()
                    .unwrap()
                    .contains("1 subagent")
            );
            choose_provider(window, "Claude Code", cx);
            assert!(
                window
                    .find("code-overview-row-one")
                    .label()
                    .unwrap()
                    .contains("1 subagent")
            );
        });
    }
}

#[gpui_kit::test]
fn archived_delegations_are_counted_without_opening_the_saved_conversation(
    cx: &mut TestAppContext,
) {
    let mut archived = numbered(2, "two", "Test login", Some("codex"));
    archived.archived = true;
    archived.number = None;
    let desk = desk_with(
        cx,
        SIZES[2],
        &[numbered(1, "one", "Login", Some("claude")), archived],
    );
    desk.deliver(
        CodeEvent::SubagentCounts([("two".to_owned(), 3)].into()),
        cx,
    );
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        assert!(
            window
                .find("code-provider-Codex")
                .label()
                .unwrap()
                .contains("3 subagents")
        );
        choose_provider(window, "Codex", cx);
        assert!(
            window
                .find("code-overview-row-two")
                .label()
                .unwrap()
                .contains("3 subagents")
        );
    });
}

#[gpui_kit::test]
fn search_keeps_a_late_subagent_visible_without_expanding_every_task(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[2]);
    let mut state = tree();
    let child = state.agents[1].clone();
    for n in 0..40 {
        state.agents.push(Agent {
            id: format!("helper-{n}"),
            session_id: Some(format!("session-{n}")),
            title: Some(format!("Verify ticket {n}")),
            ..child.clone()
        });
    }
    desk.deliver(CodeEvent::TerminalAgents(Arc::new(state)), cx);
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        window.click("code-overview-query", cx);
        window.input("Verify ticket 39", cx);
        window.render_frame(cx);
        window.click("code-terminal-row-root", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("code-private-session-title").label(),
            Some("Verify ticket 39")
        );
        assert!(
            window
                .try_find("code-private-session-member-helper-39")
                .is_some()
        );
        assert!(
            window
                .try_find("code-private-session-member-helper-30")
                .is_none()
        );
        assert!(window.try_find("code-session-more-agents").is_some());
    });
}

#[gpui_kit::test]
fn orphaned_subagents_are_reachable_without_inventing_main_sessions(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[2]);
    let mut state = tree();
    state.agents.truncate(2);
    desk.deliver(CodeEvent::TerminalAgents(Arc::new(state)), cx);
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        choose_provider(window, "Codex", cx);
        assert_eq!(
            window.find("code-provider-heading").label(),
            Some("Codex · 1 session · 2 unlinked subagents")
        );
    });
}
