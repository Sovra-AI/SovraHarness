use super::*;
use crate::code::CodeEvent;
use crate::code::board::tests::{Desk, session};
use crate::code::changes::{Against, FileStat};
use crate::code::{FileState, GitFile};

const ALL_TARGETS: [Target; 5] = [
    Target::Save,
    Target::BringIn,
    Target::PushProject,
    Target::Push,
    Target::PullRequest,
];

fn all_stages() -> [Stage; 7] {
    [
        Stage::Unsaved,
        Stage::Saved,
        Stage::InProject,
        Stage::ProjectPushed,
        Stage::Pushed,
        Stage::PullRequest(4),
        Stage::Merged,
    ]
}

/// A session in its own copy of `/garden`, with `files` the project lacks.
fn copy_card(files: &[&str]) -> Desk {
    let mut own = session("a", "/copies/a");
    own.worktree_root = Some("/copies/a".into());
    own.project = Some("/garden".into());
    let mut desk = Desk::with(&[own, session("p", "/garden")]);
    desk.see(&CodeEvent::CopyChanges {
        session_id: "a".into(),
        files: files.iter().map(|path| (*path).to_owned()).collect(),
    });
    desk
}

fn git(dirty: bool, upstream: Option<&str>, ahead: u32) -> SessionGit {
    SessionGit {
        status: Some(GitStatus {
            branch: Some("work".into()),
            commit: Some("abc".into()),
            upstream: upstream.map(str::to_owned),
            ahead,
            files: if dirty {
                vec![GitFile {
                    path: "src/lib.rs".into(),
                    original: None,
                    staged: FileState::Unchanged,
                    unstaged: FileState::Modified,
                }]
            } else {
                Vec::new()
            },
            ..GitStatus::default()
        }),
        checked: true,
        last_commit: None,
        error: None,
    }
}

fn changes(unsaved: usize) -> SessionChanges {
    SessionChanges {
        against: Against::Project {
            branch: "main".into(),
        },
        files: vec![FileStat {
            path: "src/lib.rs".into(),
            added: 3,
            removed: 1,
            created: false,
            deleted: false,
            saved: unsaved == 0,
        }],
        more: 0,
        unsaved,
    }
}

fn pull(number: u64, merged: bool) -> PullRequest {
    PullRequest {
        number,
        title: "Work".into(),
        branch: "work".into(),
        session_id: Some("a".into()),
        checks: None,
        merged,
        closed: false,
        url: format!("https://github.com/octocat/hello-world/pull/{number}"),
        head: None,
        unchecked_since: None,
    }
}

#[test]
fn stage_is_unknown_until_git_has_been_read() {
    let desk = copy_card(&["src/lib.rs"]);
    let card = desk.board.get("a").unwrap();
    assert_eq!(stage(card, None, None, None, None), None);
    assert_eq!(
        stage(
            card,
            Some(&changes(1)),
            Some(&SessionGit::default()),
            None,
            None
        ),
        None,
        "not checked yet"
    );
    let not_a_repository = SessionGit {
        checked: true,
        ..SessionGit::default()
    };
    assert_eq!(stage(card, None, Some(&not_a_repository), None, None), None);
}

#[test]
fn stage_is_unsaved_with_unsaved_files() {
    let desk = copy_card(&["src/lib.rs"]);
    let card = desk.board.get("a").unwrap();
    assert_eq!(
        stage(card, None, Some(&git(true, None, 0)), None, None),
        Some(Stage::Unsaved)
    );
    // The count knows of unsaved work the status list was too short for.
    assert_eq!(
        stage(
            card,
            Some(&changes(1)),
            Some(&git(false, None, 0)),
            None,
            None
        ),
        Some(Stage::Unsaved)
    );
    // Unsaved work comes first whatever else is true.
    assert_eq!(
        stage(
            card,
            None,
            Some(&git(true, Some("origin/work"), 0)),
            None,
            Some(&pull(4, false))
        ),
        Some(Stage::Unsaved)
    );
}

#[test]
fn stage_is_saved_when_only_commits_are_ahead() {
    let desk = copy_card(&["src/lib.rs"]);
    let card = desk.board.get("a").unwrap();
    assert_eq!(
        stage(
            card,
            Some(&changes(0)),
            Some(&git(false, None, 0)),
            None,
            None
        ),
        Some(Stage::Saved)
    );
    // Pushed once, then saved more: the new work is not online yet.
    assert_eq!(
        stage(
            card,
            None,
            Some(&git(false, Some("origin/work"), 2)),
            None,
            Some(&pull(4, false))
        ),
        Some(Stage::Saved)
    );
}

#[test]
fn stage_is_in_project_after_bring_in() {
    let mut desk = copy_card(&["src/lib.rs"]);
    desk.see(&CodeEvent::BroughtIn {
        session_id: "a".into(),
        into: "main".into(),
    });
    let card = desk.board.get("a").unwrap();
    let copy = git(false, None, 0);
    assert_eq!(
        stage(
            card,
            None,
            Some(&copy),
            Some(&git(false, Some("origin/main"), 1)),
            None
        ),
        Some(Stage::InProject)
    );
    assert_eq!(
        stage(card, None, Some(&copy), None, None),
        Some(Stage::InProject),
        "a project nobody has read is not called pushed"
    );
    assert_eq!(
        stage(
            card,
            None,
            Some(&copy),
            Some(&git(false, Some("origin/main"), 0)),
            None
        ),
        Some(Stage::ProjectPushed)
    );
}

#[test]
fn a_pushed_branch_is_pushed_then_a_pull_request_then_merged() {
    let desk = copy_card(&["src/lib.rs"]);
    let card = desk.board.get("a").unwrap();
    let online = git(false, Some("origin/work"), 0);
    assert_eq!(
        stage(card, None, Some(&online), None, None),
        Some(Stage::Pushed)
    );
    assert_eq!(
        stage(card, None, Some(&online), None, Some(&pull(4, false))),
        Some(Stage::PullRequest(4))
    );
    assert_eq!(
        stage(card, None, Some(&online), None, Some(&pull(4, true))),
        Some(Stage::Merged)
    );
    // Closed without merging: it can be proposed again.
    let mut closed = pull(4, false);
    closed.closed = true;
    assert_eq!(
        stage(card, None, Some(&online), None, Some(&closed)),
        Some(Stage::Pushed)
    );
}

#[test]
fn a_session_in_the_project_folder_goes_straight_from_saved_to_pushed() {
    let desk = copy_card(&[]);
    let card = desk.board.get("p").unwrap();
    assert!(!card.own_copy);
    assert_eq!(
        stage(card, None, Some(&git(true, None, 0)), None, None),
        Some(Stage::Unsaved)
    );
    assert_eq!(
        stage(
            card,
            None,
            Some(&git(false, Some("origin/main"), 1)),
            None,
            None
        ),
        Some(Stage::InProject)
    );
    assert_eq!(
        stage(card, None, Some(&git(false, None, 0)), None, None),
        Some(Stage::InProject),
        "no online copy yet"
    );
    assert_eq!(
        stage(
            card,
            None,
            Some(&git(false, Some("origin/main"), 0)),
            None,
            None
        ),
        Some(Stage::ProjectPushed)
    );
}

#[test]
fn plan_for_a_pull_request_saves_pushes_then_opens() {
    assert_eq!(
        plan(&Stage::Unsaved, Place::OwnCopy, Target::PullRequest),
        [Step::Save, Step::Push, Step::OpenPullRequest]
    );
}

#[test]
fn plan_skips_steps_already_done() {
    assert_eq!(
        plan(&Stage::Saved, Place::OwnCopy, Target::PullRequest),
        [Step::Push, Step::OpenPullRequest]
    );
    assert_eq!(
        plan(&Stage::Pushed, Place::OwnCopy, Target::PullRequest),
        [Step::OpenPullRequest]
    );
    assert_eq!(
        plan(&Stage::Saved, Place::OwnCopy, Target::PushProject),
        [Step::BringIn, Step::PushProject]
    );
    assert_eq!(
        plan(&Stage::InProject, Place::OwnCopy, Target::PushProject),
        [Step::PushProject]
    );
    assert_eq!(plan(&Stage::Saved, Place::OwnCopy, Target::Save), []);
    assert_eq!(
        plan(&Stage::Unsaved, Place::OwnCopy, Target::PushProject),
        [Step::Save, Step::BringIn, Step::PushProject]
    );
    assert_eq!(
        plan(&Stage::Unsaved, Place::OwnCopy, Target::BringIn),
        [Step::Save, Step::BringIn]
    );
    assert_eq!(
        plan(&Stage::Unsaved, Place::OwnCopy, Target::Push),
        [Step::Save, Step::Push]
    );
}

#[test]
fn a_session_in_the_project_never_brings_in_or_proposes() {
    assert_eq!(
        plan(&Stage::Unsaved, Place::Project, Target::PushProject),
        [Step::Save, Step::PushProject]
    );
    for stage in all_stages() {
        for target in [Target::BringIn, Target::Push, Target::PullRequest] {
            assert_eq!(
                plan(&stage, Place::Project, target),
                [],
                "{stage:?} {target:?}"
            );
        }
    }
}

#[test]
fn every_plan_is_in_path_order_ends_at_its_target_and_repeats_nothing_done() {
    for place in [Place::OwnCopy, Place::Project] {
        for stage in all_stages() {
            for target in ALL_TARGETS {
                let steps = plan(&stage, place, target);
                let Some(last) = steps.last() else { continue };
                assert_eq!(*last, target.step(), "{place:?} {stage:?} {target:?}");
                assert!(
                    !steps.contains(&Step::Merge),
                    "merging is never planned here"
                );
                for step in &steps {
                    assert!(!done(*step, &stage), "{step:?} is done at {stage:?}");
                }
                let mut sorted = steps.clone();
                sorted.sort();
                sorted.dedup();
                assert_eq!(sorted, steps, "{place:?} {stage:?} {target:?}");
            }
        }
    }
}

#[test]
fn nothing_leaves_this_computer_unless_the_target_asks_for_it() {
    for place in [Place::OwnCopy, Place::Project] {
        for stage in all_stages() {
            for target in [Target::Save, Target::BringIn] {
                assert!(
                    plan(&stage, place, target)
                        .iter()
                        .all(|step| !step.leaves_this_computer()),
                    "{place:?} {stage:?} {target:?}"
                );
            }
            // A push of the session's branch never touches the project's.
            assert!(!plan(&stage, place, Target::Push).contains(&Step::PushProject));
            assert!(!plan(&stage, place, Target::PullRequest).contains(&Step::PushProject));
            assert!(!plan(&stage, place, Target::PushProject).contains(&Step::Push));
        }
    }
}

fn ship(stage: Stage, place: Place) -> Ship {
    Ship::new(stage, place, None, "Add the export button".into())
}

#[test]
fn primary_action_is_the_next_step() {
    assert_eq!(
        actions(&ship(Stage::Unsaved, Place::OwnCopy)),
        [(Target::Save, true)]
    );
    assert_eq!(
        actions(&ship(Stage::Saved, Place::OwnCopy)),
        [
            (Target::BringIn, true),
            (Target::Push, false),
            (Target::PullRequest, false)
        ]
    );
    assert_eq!(
        actions(&ship(Stage::Pushed, Place::OwnCopy)),
        [(Target::PullRequest, true), (Target::BringIn, false)]
    );
    assert_eq!(
        actions(&ship(Stage::InProject, Place::OwnCopy)),
        [(Target::PushProject, true)]
    );
    assert_eq!(
        actions(&ship(Stage::InProject, Place::Project)),
        [(Target::PushProject, true)]
    );
    for over in [Stage::ProjectPushed, Stage::PullRequest(4), Stage::Merged] {
        assert_eq!(actions(&ship(over, Place::OwnCopy)), []);
    }
}

#[test]
fn every_offered_action_has_a_plan_and_exactly_one_is_primary() {
    for place in [Place::OwnCopy, Place::Project] {
        for stage in all_stages() {
            let offered = actions(&ship(stage.clone(), place));
            for (target, _) in &offered {
                assert!(
                    !plan(&stage, place, *target).is_empty(),
                    "{place:?} {stage:?} offers {target:?} with nothing to do"
                );
            }
            if !offered.is_empty() {
                assert_eq!(
                    offered.iter().filter(|(_, primary)| *primary).count(),
                    1,
                    "{place:?} {stage:?}"
                );
            }
        }
    }
}

#[test]
fn nothing_is_offered_while_a_step_runs_and_the_same_again_after_a_failure() {
    let mut progress = Progress::default();
    progress.apply(Step::Save, &ShipState::Started);
    let running = Ship::new(
        Stage::Unsaved,
        Place::OwnCopy,
        Some(&progress),
        String::new(),
    );
    assert_eq!(running.running, Some(Step::Save));
    assert_eq!(actions(&running), []);

    progress.apply(Step::Save, &ShipState::Done);
    assert!(progress.idle());
    progress.apply(Step::Push, &ShipState::Started);
    progress.apply(Step::Push, &ShipState::Failed("Nothing was pushed.".into()));
    let failed = Ship::new(Stage::Saved, Place::OwnCopy, Some(&progress), String::new());
    assert_eq!(failed.running, None);
    assert_eq!(
        failed.failed,
        Some((Step::Push, "Nothing was pushed.".into()))
    );
    assert!(actions(&failed).contains(&(Target::Push, false)));

    // Trying again clears what the last try said.
    progress.apply(Step::Push, &ShipState::Started);
    assert_eq!(progress.failed, None);
}

#[test]
fn the_route_shows_once_the_work_has_left_saved() {
    assert_eq!(ship(Stage::Unsaved, Place::OwnCopy).route, None);
    assert_eq!(ship(Stage::Saved, Place::OwnCopy).route, None);
    assert_eq!(
        ship(Stage::InProject, Place::OwnCopy).route,
        Some(Route::Direct)
    );
    assert_eq!(
        ship(Stage::PullRequest(4), Place::OwnCopy).route,
        Some(Route::PullRequest)
    );
    assert_eq!(
        path(Place::OwnCopy, Route::PullRequest),
        [Step::Save, Step::Push, Step::OpenPullRequest, Step::Merge]
    );
    assert_eq!(
        path(Place::OwnCopy, Route::Direct),
        [Step::Save, Step::BringIn, Step::PushProject]
    );
    assert_eq!(
        path(Place::Project, Route::Direct),
        [Step::Save, Step::PushProject]
    );
    assert_eq!(path(Place::Project, Route::PullRequest), []);
}

#[test]
fn done_marks_the_steps_behind_a_stage() {
    assert!(!done(Step::Save, &Stage::Unsaved));
    assert!(done(Step::Save, &Stage::Saved));
    assert!(done(Step::BringIn, &Stage::InProject));
    assert!(!done(Step::PushProject, &Stage::InProject));
    assert!(done(Step::PushProject, &Stage::ProjectPushed));
    assert!(done(Step::Push, &Stage::PullRequest(1)));
    assert!(done(Step::OpenPullRequest, &Stage::PullRequest(1)));
    assert!(!done(Step::Merge, &Stage::PullRequest(1)));
    assert!(done(Step::Merge, &Stage::Merged));
}

#[test]
fn steps_have_their_own_words_and_ids() {
    let mut ids: Vec<&str> = Step::ALL.iter().map(|step| step.id()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), Step::ALL.len());
    for step in Step::ALL {
        assert!(!step.label().is_empty() && step.doing().ends_with('…'));
        assert_ne!(done_notice(step, "main"), "");
    }
    assert_eq!(Target::PullRequest.label(), "Open pull request");
    assert_eq!(Stage::PullRequest(7).words(), "pull request #7 is open");
    assert_eq!(
        failed_notice(Step::Push, "Nothing was pushed."),
        "Push did not go through. Nothing was pushed."
    );
}

#[test]
fn push_failures_are_said_in_plain_words_without_gits_own() {
    let cases = [
        (
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
            "sign-in",
        ),
        (
            "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
            "sign-in",
        ),
        (
            " ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to 'https://user:hunter2@example.com/x.git'",
            "does not have yet",
        ),
        (
            " ! [rejected]        work -> work (non-fast-forward)",
            "does not have yet",
        ),
        (
            "remote: error: GH006: Protected branch update failed for refs/heads/main.",
            "pull request instead",
        ),
        (
            "remote: Permission to octocat/hello-world.git denied to someone.\nfatal: unable to access 'https://github.com/octocat/hello-world.git/': The requested URL returned error: 403",
            "may not change",
        ),
        (
            "remote: Repository not found.\nfatal: repository 'https://github.com/o/n.git/' not found",
            "could not find",
        ),
        (
            "fatal: unable to access 'https://github.com/o/n.git/': Could not resolve host: github.com",
            "internet connection",
        ),
        ("fatal: transport 'ext' not allowed", "does not push to"),
        ("something nobody has seen before", "Try again"),
        ("", "Try again"),
    ];
    for (git_said, expected) in cases {
        let words = push_failure(git_said);
        assert!(words.starts_with("Nothing was pushed."), "{words}");
        assert!(words.contains(expected), "{git_said:?} gave {words:?}");
        assert!(!words.contains("hunter2") && !words.contains("github.com"));
        assert!(!words.contains("fatal") && !words.contains("refs/"));
    }
}

fn state_with_a_copy() -> crate::code::CodeState {
    let mut own = session("a", "/copies/a");
    own.worktree_root = Some("/copies/a".into());
    own.project = Some("/garden".into());
    let mut state = crate::code::CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions: vec![own, session("p", "/garden")],
        sandboxed: false,
    });
    state.apply(&CodeEvent::CopyChanges {
        session_id: "a".into(),
        files: vec!["src/lib.rs".into()],
    });
    state
}

fn git_event(id: &str, git: &SessionGit) -> CodeEvent {
    CodeEvent::Git {
        session_id: id.into(),
        status: git.status.clone(),
    }
}

#[test]
fn the_state_folds_steps_and_says_where_a_session_stands() {
    let mut state = state_with_a_copy();
    assert_eq!(state.ship("a", String::new()), None, "git not read yet");

    state.apply(&git_event("a", &git(true, None, 0)));
    let ship = state.ship("a", "Add the button".into()).unwrap();
    assert_eq!(ship.stage, Stage::Unsaved);
    assert_eq!(ship.place, Place::OwnCopy);
    assert_eq!(ship.message, "Add the button");

    state.apply(&CodeEvent::Shipping {
        session_id: "a".into(),
        step: Step::Save,
        state: ShipState::Started,
    });
    assert_eq!(
        state.ship("a", String::new()).unwrap().running,
        Some(Step::Save)
    );
    state.apply(&CodeEvent::Shipping {
        session_id: "a".into(),
        step: Step::Save,
        state: ShipState::Done,
    });
    assert!(
        state.shipping.is_empty(),
        "a plan that went through leaves nothing"
    );

    state.apply(&git_event("a", &git(false, None, 0)));
    state.apply(&CodeEvent::Shipping {
        session_id: "a".into(),
        step: Step::Push,
        state: ShipState::Failed(NO_REMOTE.into()),
    });
    let ship = state.ship("a", String::new()).unwrap();
    assert_eq!(ship.stage, Stage::Saved);
    assert_eq!(ship.failed, Some((Step::Push, NO_REMOTE.to_owned())));

    // The project folder's own session says whether the project is pushed.
    state.apply(&CodeEvent::BroughtIn {
        session_id: "a".into(),
        into: "main".into(),
    });
    state.apply(&git_event("p", &git(false, Some("origin/main"), 1)));
    assert_eq!(
        state.ship("a", String::new()).unwrap().stage,
        Stage::InProject
    );
    assert_eq!(
        state.ship("p", String::new()).unwrap().place,
        Place::Project
    );
    state.apply(&git_event("p", &git(false, Some("origin/main"), 0)));
    assert_eq!(
        state.ship("a", String::new()).unwrap().stage,
        Stage::ProjectPushed
    );
}

#[test]
fn a_pull_request_is_kept_per_session_and_counted_when_it_wants_the_owner() {
    use crate::code::pull_requests::{Attention, ChecksSummary};
    let mut state = state_with_a_copy();
    state.apply(&git_event("a", &git(false, Some("origin/work"), 0)));
    let mut open = pull(4, false);
    open.checks = Some(ChecksSummary {
        passed: 2,
        failed: 0,
        running: 1,
    });
    let seen = |list: Vec<PullRequest>| CodeEvent::PullRequests {
        project: "/garden".into(),
        list,
        problem: None,
    };
    state.apply(&seen(vec![open.clone()]));
    assert_eq!(state.pull_request_of("a").map(|pull| pull.number), Some(4));
    assert_eq!(
        state.ship("a", String::new()).unwrap().stage,
        Stage::PullRequest(4)
    );
    assert_eq!(state.board.needs_owner(), 0, "checks still running");

    open.checks = Some(ChecksSummary {
        passed: 2,
        failed: 1,
        running: 0,
    });
    state.apply(&seen(vec![open.clone()]));
    assert_eq!(
        state.board.pull_requests_wanting_a_look(),
        [("/garden", 4, Attention::CheckFailing)]
    );
    assert_eq!(state.board.needs_owner(), 1);
    assert_eq!(
        state.board.wants_a_look(),
        0,
        "the mark beside Code is unchanged"
    );
    assert_eq!(
        state.board.in_project(Some("/elsewhere")).needs_owner(),
        0,
        "another project's page does not count it"
    );
    assert_eq!(state.board.in_project(Some("/garden")).needs_owner(), 1);

    open.checks = Some(ChecksSummary {
        passed: 3,
        failed: 0,
        running: 0,
    });
    state.apply(&seen(vec![open.clone()]));
    assert_eq!(
        state.board.pull_requests_wanting_a_look(),
        [("/garden", 4, Attention::Ready)]
    );

    open.merged = true;
    state.apply(&seen(vec![open]));
    assert_eq!(state.board.needs_owner(), 0);
    assert_eq!(state.ship("a", String::new()).unwrap().stage, Stage::Merged);
}

#[test]
fn a_copy_that_follows_another_branch_is_not_pushed_yet() {
    let desk = copy_card(&["src/lib.rs"]);
    let card = desk.board.get("a").unwrap();
    // Level with the project's branch, or with its online copy: the session's
    // own branch is still nowhere online.
    for followed in ["main", "origin/main", "/work"] {
        assert_eq!(
            stage(card, None, Some(&git(false, Some(followed), 0)), None, None),
            Some(Stage::Saved),
            "{followed}"
        );
    }
    assert_eq!(
        stage(
            card,
            None,
            Some(&git(false, Some("origin/work"), 0)),
            None,
            None
        ),
        Some(Stage::Pushed)
    );
    let status = git(false, Some("origin/main"), 0).status.unwrap();
    assert!(pushed(&status), "a project's branch may follow any name");
    assert!(!pushed_as_itself(&status));
    let mut detached = git(false, Some("origin/work"), 0).status.unwrap();
    detached.branch = None;
    assert!(!pushed_as_itself(&detached));
}

#[test]
fn a_pull_request_that_was_already_there_is_named_with_where_it_goes() {
    let said = found_notice(7, "release\n/1.0", "https://github.com/o/n/pull/7");
    assert!(said.contains("#7, into release/1.0."), "{said}");
    assert!(said.contains("did not open another"), "{said}");
    assert!(said.ends_with("https://github.com/o/n/pull/7"), "{said}");
}
