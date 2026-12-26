//! Native controls for the Git map. Inspecting history or local files never changes Git.
use super::*;
use sovra_core::code::{
    GitStatus,
    git_map::{Report, Repository},
    integration::Action,
    terminal_agents::{Agent, Provider, Snapshot},
};

const PAGE: &str = "code-git-scroll";
const COPY: &str = "/projects/garden-checkout";

fn repo() -> Repository {
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|letter| letter.repeat(40));
    let mut repo = Repository::parse(
        PROJECT,
        &format!("worktree {PROJECT}\0HEAD {a}\0branch refs/heads/main\0\0worktree {COPY}\0HEAD {b}\0branch refs/heads/topic\0\0"),
        &format!("main\0{a}\0refs/remotes/origin/main\0origin\0refs/heads/main\0ahead 2, behind 1\0Merge\ntopic\0{b}\0\0\0\0\0Feature\nother\0{c}\0\0\0\0\0Fix\n"),
    )
    .expect("fixture describes two checked-out branches");
    repo.rows[0].set_status(GitStatus::parse(&format!(
        "# branch.head main\0# branch.oid {a}\0? docs/ideas.md\x001 MM N... 100644 100644 100644 abc abc src/code.rs\0"
    )));
    let who = "Maya\x002026-12-25 09:05:00 +0400";
    repo.set_history(&format!(
        "{a}\0{b} {c}\0{who}\0Merge\0{b}\0{d}\0{who}\0Feature\0{c}\0{d}\0{who}\0Fix\0{d}\0\0{who}\0Initial\0"
    ));
    repo
}

fn open_map(desk: &Desk, repo: Repository, cx: &mut TestAppContext) {
    desk.drain();
    desk.draw(cx, |window, cx| {
        window.click("code-git-map", cx);
        window.render_frame(cx);
    });
    let CodeCommand::GitMap { project, request } = take(&desk.commands) else {
        panic!("Git requested the selected project")
    };
    desk.deliver(
        CodeEvent::GitMap(std::sync::Arc::new(Report {
            project,
            request,
            result: Ok(Some(repo)),
        })),
        cx,
    );
}

#[gpui_kit::test]
fn a_nested_project_shows_the_whole_checkout_before_any_update(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[2]);
    let mut nested = repo();
    nested.rows[0].worktree.as_mut().unwrap().path = "/projects".into();
    open_map(&desk, nested, cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        let warning = "Git covers the whole checkout at /projects. Pulls and merges can change files outside this folder.";
        assert_eq!(window.find("code-git-scope").label(), Some(warning));
        reveal(window, PAGE, "code-git-pull", cx);
        window.click("code-git-pull", cx);
        window.render_frame(cx);
        assert_eq!(window.find("code-git-scope").label(), Some(warning));
        window.click("code-git-map", cx);
        window.render_frame(cx);
        assert!(window.try_find("git-review-title").is_some());
        assert!(window.try_find("git-review-approve").is_none());
    });
}

#[gpui_kit::test]
fn changes_and_history_stay_read_only_and_fit_both_themes(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let desk = two_projects(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            open_map(&desk, repo(), cx);
            desk.draw(cx, |window, cx| {
                reveal(window, PAGE, "code-git-branch-0", cx);
                let label = window.find("code-git-branch-0").label().unwrap().to_owned();
                assert!(label.contains("main") && label.contains("2 changed files"));
                assert!(label.contains("2 outgoing") && label.contains("1 incoming"));
                reveal(window, PAGE, "code-git-changes-0", cx);
                window.click("code-git-changes-0", cx);
                reveal(window, PAGE, "code-git-path-0-0", cx);
                assert_eq!(
                    window.find("code-git-path-0-0").label(),
                    Some("Untracked · docs/ideas.md")
                );
                reveal(window, PAGE, "code-git-path-0-1", cx);
                let both = window.find("code-git-path-0-1").label().unwrap().to_owned();
                assert!(both.contains("Staged") && both.contains("Unstaged"));
                reveal(window, PAGE, "code-git-history", cx);
                window.click("code-git-history", cx);
                reveal(window, PAGE, "code-git-commit-0", cx);
                assert!(
                    window
                        .find("code-git-commit-0")
                        .label()
                        .unwrap()
                        .contains("Merge")
                );
                window.click("code-git-commit-0", cx);
                reveal(window, PAGE, "code-git-parents-0", cx);
                let parents = window
                    .find("code-git-parents-0")
                    .label()
                    .unwrap()
                    .to_owned();
                assert!(parents.contains("bbbbbbbb") && parents.contains("cccccccc"));
                reveal(window, PAGE, "code-git-copy-commit-0", cx);
                if at == SIZES[2] {
                    window.click("code-git-copy-commit-0", cx);
                    assert_eq!(
                        cx.read_from_clipboard().unwrap().text().unwrap(),
                        "a".repeat(40)
                    );
                }
                reveal(window, PAGE, "code-git-commit-3", cx);
                reveal(window, PAGE, "code-git-branches", cx);
                window.click("code-git-branches", cx);
                reveal(window, PAGE, "code-git-changes-0", cx);
                assert!(window.try_find("code-git-commit-0").is_none());
            });
            assert!(
                !desk
                    .drain()
                    .iter()
                    .any(|c| matches!(c, Command::Code(CodeCommand::Integrate(_))))
            );
        }
    }
}

fn team(root_folder: &str) -> CodeEvent {
    let root = Agent {
        id: "codex-main".into(),
        provider: Provider::Codex,
        project: PROJECT.into(),
        folder: root_folder.into(),
        session_id: Some("main-task".into()),
        title: Some("Update the calendar".into()),
        ..Agent::default()
    };
    let helper = Agent {
        id: "codex-helper".into(),
        folder: COPY.into(),
        parent_session_id: Some("main-task".into()),
        session_id: Some("child".into()),
        is_subagent: true,
        title: Some("Count dates".into()),
        activity: Some("Waiting for input".into()),
        ..root.clone()
    };
    CodeEvent::TerminalAgents(std::sync::Arc::new(Snapshot {
        agents: vec![root, helper],
        ..Snapshot::default()
    }))
}

#[gpui_kit::test]
fn a_session_in_two_folders_has_distinct_links_to_the_same_conversation(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[2]);
    desk.deliver(team(PROJECT), cx);
    open_map(&desk, repo(), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-terminal-git-codex-main", cx);
        reveal(window, PAGE, "code-git-branch-1", cx);
        window.click("code-git-branch-1", cx);
        let id = "code-terminal-git-tree-1-codex-main";
        reveal(window, PAGE, id, cx);
        assert_eq!(
            window.find("code-terminal-git-codex-main").label(),
            window.find(id).label()
        );
        window.click(id, cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::ViewTerminalSession {
            agent: Some("codex-main".into())
        }
    );
}

#[gpui_kit::test]
fn git_links_one_session_for_a_team_and_opens_its_main_conversation(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[1]);
    desk.deliver(team(COPY), cx);
    open_map(&desk, repo(), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-search", cx);
        window.click("code-git-search", cx);
        window.input("calendar", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-git-branch-0").is_none());
        reveal(window, PAGE, "code-git-branch-1", cx);
        let info = window.find("code-git-branch-1").label().unwrap().to_owned();
        assert!(
            info.contains("1 session") && info.contains("Needs you"),
            "{info}"
        );
        window.click("code-git-branch-1", cx);
        reveal(window, PAGE, "code-terminal-git-tree-1-codex-main", cx);
        assert!(
            window
                .try_find("code-terminal-git-tree-1-codex-helper")
                .is_none()
        );
        window.click("code-terminal-git-tree-1-codex-main", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::ViewTerminalSession {
            agent: Some("codex-main".into())
        }
    );
}

#[gpui_kit::test]
fn pulling_is_a_separate_review_and_never_an_implicit_sync(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[1]);
    open_map(&desk, repo(), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-pull", cx);
        window.click("code-git-pull", cx);
        window.render_frame(cx);
        assert!(window.try_find("git-review-approve").is_none());
    });
    let CodeCommand::Integrate(request) = take(&desk.commands) else {
        panic!("expected a review request")
    };
    assert_eq!(request.action, Action::List);
    assert!(request.source.is_empty() && !request.confirmed);
}

#[gpui_kit::test]
fn a_local_upstream_has_no_pull_and_a_missing_remote_can_be_reviewed(cx: &mut TestAppContext) {
    for (upstream, pull, text) in [
        (
            "refs/heads/origin/main\0.\0refs/heads/origin/main\0ahead 1",
            false,
            "Local branch",
        ),
        (
            "refs/remotes/origin/main\0origin\0refs/heads/main\0gone",
            true,
            "No local record",
        ),
    ] {
        let desk = two_projects(cx, SIZES[2]);
        let repo = Repository::parse(
            PROJECT,
            &format!("worktree {PROJECT}\0HEAD abc\0branch refs/heads/main\0\0"),
            &format!("main\0abc\0{upstream}\0First\n"),
        )
        .unwrap();
        open_map(&desk, repo, cx);
        desk.draw(cx, |window, cx| {
            reveal(window, PAGE, "code-git-branch-0", cx);
            assert!(
                window
                    .find("code-git-branch-0")
                    .label()
                    .unwrap()
                    .contains(text)
            );
            assert_eq!(window.try_find("code-git-pull").is_some(), pull);
            if pull {
                window.click("code-git-pull", cx);
            }
        });
        if pull {
            let CodeCommand::Integrate(request) = take(&desk.commands) else {
                panic!("expected a pull review")
            };
            assert_eq!(request.action, Action::List);
            assert!(!request.confirmed);
        }
    }
}

#[gpui_kit::test]
fn git_session_titles_and_search_stay_private_on_a_paired_phone(cx: &mut TestAppContext) {
    use crate::remote_control::{pair, request};
    use sovra_core::{development::UiRequest, remote_control::ErrorCode};

    let desk = two_projects(cx, SIZES[2]);
    let CodeEvent::TerminalAgents(mut view) = from_terminals() else {
        unreachable!()
    };
    std::sync::Arc::make_mut(&mut view).agents[0].title = Some("Private session".to_owned());
    desk.deliver(CodeEvent::TerminalAgents(view), cx);
    open_map(&desk, repo(), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-terminal-git-claude-42", cx);
    });
    pair(cx, &desk.events);
    let protected = |cx: &mut TestAppContext| {
        for operation in [UiRequest::Inspect {}, UiRequest::Screenshot {}] {
            let failure = request(cx, &desk.events, &desk.commands, None, operation).unwrap_err();
            assert_eq!(failure.code, ErrorCode::InvalidRequest);
        }
    };
    protected(cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-search", cx);
        window.click("code-git-search", cx);
        window.input("private", cx);
    });
    // The search change closes the details in an input subscription. Wait
    // for it to run so the check below exercises the query alone.
    desk.draw(cx, |window, _| {
        assert!(window.try_find("code-private-git-query").is_some());
        assert!(window.try_find("code-git-branch-0").is_some());
        assert!(window.try_find("code-terminal-git-claude-42").is_none());
    });
    protected(cx);
}

#[gpui_kit::test]
fn escape_steps_out_of_history_and_a_commit_can_filter_branches(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[2]);
    let mut repo = repo();
    // A reference in a message is not a branch pointing at that commit.
    repo.rows[2].subject = format!("Revert {}", "b".repeat(40));
    open_map(&desk, repo, cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-history", cx);
        window.click("code-git-history", cx);
        reveal(window, PAGE, "code-git-commit-1", cx);
        window.click("code-git-commit-1", cx);
        reveal(window, PAGE, "code-git-parents-1", cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-git-parents-1").is_none());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-git-commit-1").is_none());
        reveal(window, PAGE, "code-git-history", cx);
        window.click("code-git-history", cx);
        reveal(window, PAGE, "code-git-commit-1", cx);
        window.click("code-git-commit-1", cx);
        reveal(window, PAGE, "code-git-here-1", cx);
        window.click("code-git-here-1", cx);
        reveal(window, PAGE, "code-git-branch-1", cx);
        assert!(window.try_find("code-git-branch-0").is_none());
        assert!(window.try_find("code-git-branch-2").is_none());
    });
}

#[gpui_kit::test]
fn closing_a_pending_review_ignores_late_results_without_losing_the_branch(
    cx: &mut TestAppContext,
) {
    use sovra_core::code::integration::{Phase, Report as Review};

    let desk = two_projects(cx, SIZES[1]);
    open_map(&desk, repo(), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-branch-1", cx);
        window.click("code-git-branch-1", cx);
        reveal(window, PAGE, "code-git-merge-1", cx);
        assert_eq!(
            window.find("code-git-destination-1").label(),
            Some("Merge destination · main")
        );
        window.click("code-git-merge-1", cx);
        reveal(window, "code-git-review-scroll", "git-review-back", cx);
        window.click("git-review-back", cx);
    });
    let CodeCommand::Integrate(req) = take(&desk.commands) else {
        panic!("expected a review request")
    };
    let mut report = Review::start(&req);
    report.finish(Phase::Ready, "Review the changes");
    desk.deliver(CodeEvent::Integration(std::sync::Arc::new(report)), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-merge-1", cx);
        assert!(window.try_find("git-review-approve").is_none());
    });
    assert!(
        !desk
            .drain()
            .iter()
            .any(|c| matches!(c, Command::Code(CodeCommand::Integrate(_))))
    );
}

#[gpui_kit::test]
fn a_detached_checkout_never_offers_itself_as_a_destination(cx: &mut TestAppContext) {
    let desk = two_projects(cx, SIZES[1]);
    let repo = Repository::parse(
        PROJECT,
        &format!("worktree {PROJECT}\0HEAD abc\0detached\0\0"),
        "topic\0def\0\0\0\0\0Feature\n",
    )
    .unwrap();
    open_map(&desk, repo, cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-branch-0", cx);
        assert!(
            window
                .find("code-git-branch-0")
                .label()
                .unwrap()
                .contains("Detached at abc")
        );
        reveal(window, PAGE, "code-git-branch-1", cx);
        window.click("code-git-branch-1", cx);
        reveal(window, PAGE, "code-git-tip-1", cx);
        assert!(window.try_find("code-git-merge-1").is_none());
        assert!(window.try_find("code-git-pull").is_none());
    });
}

#[gpui_kit::test]
fn switching_projects_keeps_a_running_pull_until_it_finishes(cx: &mut TestAppContext) {
    use sovra_core::code::integration::{Phase, Report as Review};
    let desk = two_projects(cx, SIZES[1]);
    open_map(&desk, repo(), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-pull", cx);
        window.click("code-git-pull", cx);
    });
    let CodeCommand::Integrate(preview) = take(&desk.commands) else {
        panic!("expected a review request")
    };
    let mut report = Review::start(&preview);
    report.upstream = "origin/main".into();
    report.target = "main".into();
    report.head = "a".repeat(40);
    report.finish(Phase::Ready, "Check where to pull");
    desk.deliver(CodeEvent::Integration(std::sync::Arc::new(report)), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, "code-git-review-scroll", "git-review-approve", cx);
        window.click("git-review-approve", cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("git-review-back").is_none());
        assert!(window.try_find("git-review-status").is_some());
    });
    let CodeCommand::Integrate(pull) = take(&desk.commands) else {
        panic!("expected a pull")
    };
    assert_eq!(pull.action, Action::Pull);
    desk.deliver(chosen(RECIPES), cx);
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("code-git-scroll").is_some());
    });
    let CodeCommand::GitMap { project, request } = take(&desk.commands) else {
        panic!("expected a map for recipes")
    };
    assert_eq!(project, RECIPES);
    let recipes = Repository::parse(
        RECIPES,
        &format!("worktree {RECIPES}\0HEAD def\0branch refs/heads/main\0\0"),
        "main\0def\0refs/remotes/origin/main\0origin\0refs/heads/main\0\0Recipes\n",
    )
    .unwrap();
    desk.deliver(
        CodeEvent::GitMap(std::sync::Arc::new(Report {
            project,
            request,
            result: Ok(Some(recipes)),
        })),
        cx,
    );
    let mut progress = Review::start(&pull);
    progress.step("Downloading updates");
    desk.deliver(
        CodeEvent::Integration(std::sync::Arc::new(progress.clone())),
        cx,
    );
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-active-update", cx);
        let label = window
            .find("code-git-active-update")
            .label()
            .unwrap()
            .to_owned();
        assert!(label.contains("garden") && label.contains("Downloading updates"));
        reveal(window, PAGE, "code-git-pull", cx);
        assert_eq!(window.find("code-git-pull").disabled(), Some(true));
        reveal(window, PAGE, "code-git-show-progress", cx);
        window.click("code-git-show-progress", cx);
    });
    assert_eq!(
        take(&desk.commands),
        CodeCommand::ChooseProject {
            folder: PROJECT.into()
        }
    );
    // The update can finish before the switch event lands.
    progress.finish(Phase::Done, "Up to date");
    desk.deliver(CodeEvent::Integration(std::sync::Arc::new(progress)), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, PAGE, "code-git-pull", cx);
        assert_ne!(window.find("code-git-pull").disabled(), Some(true));
        assert!(window.try_find("code-git-active-update").is_none());
    });
    desk.deliver(chosen(PROJECT), cx);
    desk.draw(cx, |window, cx| {
        reveal(window, "code-git-review-scroll", "git-review-status", cx);
        assert_eq!(window.find("git-review-status").label(), Some("Up to date"));
    });
}
