use super::*;
use crate::code::board::tests::{Desk, call, ended, session, started};
use crate::code::{CallState, CodeEvent, CodeState};

const GARDEN: &str = "/home/sam/garden";
const RECIPES: &str = "/home/sam/recipes";

fn archived(id: &str, folder: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        archived: true,
        ..session(id, folder)
    }
}

fn desk() -> (Vec<CodeSessionSummary>, Desk) {
    let sessions = vec![
        session("a1", GARDEN),
        session("a2", GARDEN),
        session("b1", RECIPES),
    ];
    let desk = Desk::with(&sessions);
    (sessions, desk)
}

#[test]
fn choosing_a_project_puts_it_in_front_and_back_on_the_list() {
    let mut choice = ProjectChoice::default();
    assert!(choice.choose(GARDEN));
    assert!(!choice.choose(&format!("{GARDEN}/")), "the same folder");
    assert!(choice.choose(RECIPES));
    assert!(choice.hide(GARDEN));
    assert_eq!(choice.hidden, vec![GARDEN.to_owned()]);
    assert!(choice.choose(GARDEN));
    assert_eq!(choice.hidden, Vec::<String>::new());
    assert_eq!(choice.chosen.as_deref(), Some(GARDEN));
    assert!(!choice.choose("   ".trim()), "nothing to choose");
}

#[test]
fn the_project_in_front_cannot_be_removed_and_removal_is_bounded() {
    let mut choice = ProjectChoice::default();
    choice.choose(GARDEN);
    assert!(!choice.hide(GARDEN));
    assert!(choice.hide(RECIPES));
    assert!(!choice.hide(RECIPES), "already removed");
    for index in 0..MAX_HIDDEN + 3 {
        choice.hide(&format!("/old/{index}"));
    }
    assert_eq!(choice.hidden.len(), MAX_HIDDEN);
    assert!(choice.is_valid());
    assert!(!choice.hidden.contains(&RECIPES.to_owned()), "oldest goes");
}

#[test]
fn opening_an_agent_brings_its_project_to_the_front() {
    let mut choice = ProjectChoice::default();
    choice.choose(RECIPES);
    assert!(choice.follow(&session("a1", GARDEN)));
    assert_eq!(choice.chosen.as_deref(), Some(GARDEN));
    // An agent in its own copy belongs to the project it was copied from.
    let copy = CodeSessionSummary {
        project: Some(RECIPES.into()),
        ..session("b2", "/home/sam/.sovra/worktrees/recipes-b2")
    };
    assert!(choice.follow(&copy));
    assert_eq!(choice.chosen.as_deref(), Some(RECIPES));
    assert!(!choice.follow(&copy), "already in front: nothing to save");
}

#[test]
fn a_saved_choice_is_checked_before_it_is_trusted() {
    assert!(ProjectChoice::default().is_valid());
    let bad = ProjectChoice {
        chosen: Some(String::new()),
        hidden: Vec::new(),
        ..Default::default()
    };
    assert!(!bad.is_valid());
    let nul = ProjectChoice {
        chosen: None,
        hidden: vec!["/a\0b".into()],
        ..Default::default()
    };
    assert!(!nul.is_valid());
    let json = serde_json::to_string(&ProjectChoice::default()).unwrap();
    assert_eq!(json, "{}");
    let read: ProjectChoice = serde_json::from_str(r#"{"chosen":"/x"}"#).unwrap();
    assert_eq!(read.chosen.as_deref(), Some("/x"));
}

#[test]
fn the_list_has_every_project_by_name_with_what_waits_there() {
    let (sessions, mut desk) = desk();
    desk.see(&started("a1"));
    desk.see(&call("a1", "1", CallState::Asking, None));
    desk.see(&started("b1"));
    let list = entries(
        &sessions,
        &desk.board,
        &ProjectChoice::default(),
        Some(RECIPES),
    );
    let names: Vec<&str> = list.iter().map(|project| project.name.as_str()).collect();
    assert_eq!(names, ["garden", "recipes"]);
    let garden = &list[0];
    assert_eq!((garden.agents, garden.needs_you), (2, 1));
    assert!(!garden.current && garden.waiting());
    assert_eq!(garden.marker().as_deref(), Some("1 needs you"));
    assert_eq!(garden.label(), "Show project garden, 1 needs you");
    let recipes = &list[1];
    assert!(recipes.current && !recipes.waiting());
    assert_eq!(recipes.line(), "1 session · 1 working");
    assert_eq!(recipes.label(), "Project recipes, showing");
}

#[test]
fn a_marker_says_only_the_most_pressing_thing() {
    let mut project = ProjectEntry {
        folder: GARDEN.into(),
        name: "garden".into(),
        agents: 4,
        archived: 0,
        needs_you: 0,
        stuck: 0,
        finished: 0,
        working: 0,
        current: false,
        distinct_path: None,
    };
    assert_eq!(project.marker(), None);
    assert_eq!(project.line(), "4 sessions");
    project.finished = 2;
    assert_eq!(project.marker().as_deref(), Some("2 finished"));
    // Finished work is news, not an alarm: no bell for it.
    assert!(project.waiting() && !project.calls_you());
    project.stuck = 1;
    assert!(project.calls_you());
    assert_eq!(project.marker().as_deref(), Some("1 couldn't finish"));
    project.needs_you = 2;
    assert_eq!(project.marker().as_deref(), Some("2 need you"));
    assert_eq!(project.line(), "2 need you");
}

#[test]
fn a_finished_agent_marks_its_project_until_the_person_looks() {
    let (sessions, mut desk) = desk();
    desk.see(&started("b1"));
    desk.see(&ended("b1", None));
    let list = entries(
        &sessions,
        &desk.board,
        &ProjectChoice::default(),
        Some(GARDEN),
    );
    assert_eq!(list[1].marker().as_deref(), Some("1 finished"));
    desk.see(&CodeEvent::Seen {
        session_id: "b1".into(),
    });
    let list = entries(
        &sessions,
        &desk.board,
        &ProjectChoice::default(),
        Some(GARDEN),
    );
    assert_eq!(list[1].marker(), None);
}

#[test]
fn a_removed_project_stays_off_the_list_until_an_agent_works_there_again() {
    let sessions = vec![session("a1", GARDEN), archived("b1", RECIPES)];
    let desk = Desk::with(&sessions);
    let mut choice = ProjectChoice::default();
    choice.choose(GARDEN);
    let list = entries(&sessions, &desk.board, &choice, Some(GARDEN));
    assert_eq!(
        list.len(),
        2,
        "a project of archived agents is still a project"
    );
    assert!(list[1].removable() && !list[0].removable());
    assert_eq!(list[1].line(), "No sessions yet");
    choice.hide(RECIPES);
    let list = entries(&sessions, &desk.board, &choice, Some(GARDEN));
    assert_eq!(list.len(), 1);
    // An agent on the list keeps its project on the list.
    let back = vec![session("a1", GARDEN), session("b2", RECIPES)];
    let desk = Desk::with(&back);
    assert_eq!(entries(&back, &desk.board, &choice, Some(GARDEN)).len(), 2);
}

#[test]
fn the_project_in_front_is_the_choice_then_the_open_agent_then_the_latest() {
    let sessions = vec![
        archived("z", "/old"),
        session("b1", RECIPES),
        session("a1", GARDEN),
    ];
    let none = ProjectChoice::default();
    assert_eq!(current(&[], &none, None), None);
    assert_eq!(current(&sessions, &none, None).as_deref(), Some(RECIPES));
    assert_eq!(
        current(&sessions, &none, Some(&sessions[2])).as_deref(),
        Some(GARDEN)
    );
    let chosen = ProjectChoice {
        chosen: Some(format!("{RECIPES}/")),
        hidden: Vec::new(),
        ..Default::default()
    };
    assert_eq!(
        current(&sessions, &chosen, Some(&sessions[2])).as_deref(),
        Some(RECIPES)
    );
}

#[test]
fn a_chosen_project_with_no_agents_is_still_on_the_list() {
    let sessions = vec![session("a1", GARDEN)];
    let desk = Desk::with(&sessions);
    let list = entries(
        &sessions,
        &desk.board,
        &ProjectChoice::default(),
        Some("/new/blog"),
    );
    let blog = list.iter().find(|project| project.current).unwrap();
    assert_eq!((blog.name.as_str(), blog.agents), ("blog", 0));
    assert!(!blog.removable(), "the one in front stays");
}

fn many(count: usize) -> Vec<ProjectEntry> {
    (0..count)
        .map(|index| ProjectEntry {
            folder: format!("/p/{index:02}"),
            name: format!("{index:02}"),
            agents: 1,
            archived: 0,
            needs_you: 0,
            stuck: 0,
            finished: 0,
            working: 0,
            current: false,
            distinct_path: None,
        })
        .collect()
}

#[test]
fn a_long_list_keeps_the_one_in_front_and_what_waits_and_says_how_many_more() {
    let few = many(MAX_SHOWN);
    assert_eq!(shown(&few, "", false), (few.iter().collect(), 0));
    let mut list = many(10);
    list[9].current = true;
    list[8].needs_you = 1;
    let (kept, left) = shown(&list, "", false);
    let names: Vec<&str> = kept.iter().map(|project| project.name.as_str()).collect();
    assert_eq!(names, ["00", "01", "02", "03", "08", "09"]);
    assert_eq!(left, 4);
    assert_eq!(shown(&list, "", true).0.len(), 10);
    // A search reaches every project, by name or folder.
    let (found, left) = shown(&list, " 05 ", false);
    assert_eq!((found.len(), left), (1, 0));
    assert_eq!(shown(&list, "/p/", false).0.len(), 10);
}

#[test]
fn code_state_follows_the_opened_agent_and_takes_the_saved_choice() {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions: vec![session("a1", GARDEN), session("b1", RECIPES)],
        sandboxed: false,
    });
    assert_eq!(state.current_project().as_deref(), Some(GARDEN));
    state.apply(&CodeEvent::Projects(ProjectChoice {
        chosen: Some(RECIPES.into()),
        hidden: Vec::new(),
        ..Default::default()
    }));
    assert_eq!(state.current_project().as_deref(), Some(RECIPES));
    let here = state.project_board();
    assert!(here.get("b1").is_some() && here.get("a1").is_none());
    assert_eq!(state.board.cards().len(), 2, "the whole board is untouched");
    state.apply(&CodeEvent::Opened(session("a1", GARDEN)));
    assert_eq!(state.current_project().as_deref(), Some(GARDEN));
    let list = state.project_entries();
    assert!(
        list.iter()
            .any(|project| project.current && project.name == "garden")
    );
}

#[test]
fn code_reopens_an_agent_of_the_project_in_front_never_another_projects() {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Projects(ProjectChoice {
        chosen: Some(RECIPES.into()),
        hidden: Vec::new(),
        ..Default::default()
    }));
    state.apply(&CodeEvent::Loaded {
        sessions: vec![
            session("a1", GARDEN),
            session("b1", RECIPES),
            session("b2", RECIPES),
        ],
        sandboxed: false,
    });
    assert_eq!(state.active.as_deref(), Some("b1"), "not the latest, a1");
    assert!(state.is_here("b2") && !state.is_here("a1"));
    // Archiving it opens the next one of the same project.
    state.apply(&CodeEvent::Archived {
        session_id: "b1".into(),
    });
    assert_eq!(state.active.as_deref(), Some("b2"));
    assert_eq!(state.current_project().as_deref(), Some(RECIPES));
}

#[test]
fn an_opened_project_without_agents_stays_on_the_list_until_removed() {
    let sessions = vec![session("a1", GARDEN)];
    let desk = Desk::with(&sessions);
    let mut choice = ProjectChoice::default();
    choice.choose("/new/shop");
    // Another project is opened: the empty one does not vanish on its own.
    choice.choose(GARDEN);
    let list = entries(&sessions, &desk.board, &choice, Some(GARDEN));
    let shop = list.iter().find(|project| project.name == "shop").unwrap();
    assert!(shop.removable() && shop.agents == 0);
    assert!(choice.hide("/new/shop"));
    let list = entries(&sessions, &desk.board, &choice, Some(GARDEN));
    assert!(list.iter().all(|project| project.name != "shop"));
}

#[test]
fn all_projects_is_left_by_picking_one_and_kept_when_an_agent_opens() {
    let mut choice = ProjectChoice::default();
    choice.choose(GARDEN);
    assert!(choice.show_everything());
    assert!(!choice.show_everything(), "already showing");
    choice.follow(&session("b1", RECIPES));
    assert!(
        choice.everything,
        "an agent opened from anywhere keeps All projects"
    );
    assert_eq!(choice.chosen.as_deref(), Some(RECIPES));
    // Under All projects the one last in front may be removed too.
    let mut hiding = choice.clone();
    assert!(hiding.hide(RECIPES));
    assert_eq!(hiding.chosen, None);
    assert!(
        choice.choose(RECIPES),
        "picking the same project leaves All projects"
    );
    assert!(!choice.everything);
    let json = serde_json::to_string(&ProjectChoice::default()).unwrap();
    assert_eq!(
        json, "{}",
        "nothing new is saved for someone who never used it"
    );
}

#[test]
fn code_state_shows_every_projects_agents_under_all_projects() {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions: vec![session("a1", GARDEN), session("b1", RECIPES)],
        sandboxed: false,
    });
    state.apply(&CodeEvent::Projects(ProjectChoice {
        chosen: Some(RECIPES.into()),
        everything: true,
        ..Default::default()
    }));
    let board = state.project_board();
    assert!(board.get("a1").is_some() && board.get("b1").is_some());
    assert!(state.is_here("a1") && state.is_here("b1"));
    assert!(
        state
            .project_entries()
            .iter()
            .all(|project| !project.current),
        "no single project is shown"
    );
    assert_eq!(
        state.current_project().as_deref(),
        Some(RECIPES),
        "new agents still go here"
    );
}

#[test]
fn two_projects_with_one_name_are_told_apart_by_their_folder() {
    let sessions = vec![
        session("a1", "/home/sam/garden"),
        session("a2", "/home/sam/old/garden"),
        session("b1", RECIPES),
    ];
    let desk = Desk::with(&sessions);
    let list = entries(
        &sessions,
        &desk.board,
        &ProjectChoice::default(),
        Some(RECIPES),
    );
    let gardens: Vec<&ProjectEntry> = list.iter().filter(|p| p.name == "garden").collect();
    assert_eq!(gardens.len(), 2);
    assert!(gardens.iter().all(|p| p.distinct_path.is_some()));
    assert_eq!(gardens[1].heading(), "old/garden");
    assert_eq!(
        gardens[1].label(),
        "Show project garden in /home/sam/old/garden"
    );
    let recipes = list.iter().find(|p| p.name == "recipes").unwrap();
    assert_eq!(recipes.heading(), "recipes");
}

#[test]
fn a_typed_folder_must_be_one_full_path() {
    let home = Some("/home/sam");
    assert_eq!(typed_folder_problem("/home/sam/garden", home), None);
    assert_eq!(typed_folder_problem("~/Projects/my-app", home), None);
    assert_eq!(typed_folder_problem("~", home), None);
    assert_eq!(typed_folder_problem(r"C:\Users\sam\garden", None), None);
    assert_eq!(typed_folder_problem(r"\\server\share", None), None);
    for refused in [
        "",
        "   ",
        "my-app",
        "Projects/garden",
        "./garden",
        "../garden",
        "/home/sam/a\nb",
        // New typing landed in the old text (seen in a real test).
        "/home/sam/Documents//home/sam/Documents/notes-appTesting/bakery",
        "/home/sam/garden/home/sam/recipes",
        "/home/sam/~/garden",
        r"C:\a C:\b",
    ] {
        assert!(typed_folder_problem(refused, home).is_some(), "{refused:?}");
    }
}

#[test]
fn same_named_projects_show_the_distinction_before_a_long_shared_path_is_clipped() {
    let sessions = vec![
        session("a", "/home/sam/work/clients/north/shop"),
        session("b", "/home/sam/work/clients/south/shop"),
        session("c", "/home/sam/work/clients/south/old/shop"),
        session("d", r"C:\Users\Sam\left\garden"),
        session("e", r"C:\Users\Sam\right\garden"),
    ];
    let desk = Desk::with(&sessions);
    let list = entries(&sessions, &desk.board, &ProjectChoice::default(), None);
    let headings: Vec<_> = list.iter().map(ProjectEntry::heading).collect();
    assert_eq!(
        headings,
        [
            r"left\garden",
            r"right\garden",
            "north/shop",
            "south/old/shop",
            "south/shop"
        ]
    );
    assert_eq!(
        list[2].label(),
        "Show project shop in /home/sam/work/clients/north/shop"
    );
}
