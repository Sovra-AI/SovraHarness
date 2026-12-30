use std::collections::BTreeSet;

use super::*;
use crate::mcp::{ConnectFailure, copy_is_plain};
use crate::workflow_builder::testing::{looks, notion, notion_to_change, service};

const MONDAY: &str = "Every Monday morning check my Notion for tasks due this week and tell me.";

fn said(sentences: &[&str]) -> Vec<String> {
    apps_said(Vec::new(), sentences.iter().copied(), &[])
}

fn plan(asked: &str, lines: &[&str], services: &[McpService]) -> Needs {
    let said = apps_said(Vec::new(), [asked], services);
    Needs::of_plan(&said, lines, services, &BTreeSet::new())
}

fn states(needs: &Needs) -> Vec<(&str, &NeedState)> {
    needs
        .iter()
        .map(|need| (need.name.as_str(), &need.state))
        .collect()
}

#[test]
fn an_app_is_named_and_an_ordinary_word_is_none() {
    assert_eq!(said(&[MONDAY]), ["Notion"]);
    assert_eq!(
        said(&["put what you find in notion into Slack and my trello board"]),
        ["Notion", "Slack", "Trello"]
    );
    assert_eq!(
        said(&["read my google calendar and GitHub"]),
        ["Google Calendar", "GitHub"]
    );
    for ordinary in [
        "a notion of what a linear plan is",
        "cut me some slack and give me your outlook on it",
        "Every Monday at ten, on my canvas",
        "square brackets, a stripe and an asanas class",
    ] {
        assert_eq!(said(&[ordinary]), Vec::<String>::new(), "{ordinary}");
    }
}

#[test]
fn one_that_is_to_be_left_out_is_gone() {
    for leaves_out in [
        "Change the plan: do it without Notion.",
        "leave Notion out",
        "Please leave out my Notion",
        "don't use Notion",
        "do not use my notion for that",
        "no Notion",
    ] {
        assert_eq!(
            said(&[MONDAY, leaves_out]),
            Vec::<String>::new(),
            "{leaves_out}"
        );
    }
    assert_eq!(said(&[MONDAY, "use Linear instead of Notion"]), ["Linear"]);
    assert_eq!(
        said(&["do it without Notion but with Todoist"]),
        ["Todoist"]
    );
    for keeps in [
        "Don't forget to look in Notion",
        "which tasks are not done in Notion?",
        "tasks without a date in Notion",
        "tell me when there are no tasks in Notion",
    ] {
        assert_eq!(said(&[keeps]), ["Notion"], "{keeps}");
    }
}

#[test]
fn what_a_plan_needs_comes_from_the_person_and_from_its_lines() {
    let lines = ["Every Monday at 9:00", "Look up the tasks due this week"];
    let needs = plan(MONDAY, &lines, &[]);
    let [need] = &needs.0[..] else {
        panic!("{needs:?}")
    };
    let NeedState::NotConnected(app) = need.state else {
        panic!("{need:?}")
    };
    assert_eq!(app.address, "https://mcp.notion.com/mcp");
    assert_eq!(need.words(), "Notion is not connected yet.");
    assert_eq!(
        needs.why_it_waits().unwrap(),
        "Build it waits until Notion is connected."
    );
    let by_its_lines = plan("Check my tasks", &["Look in Linear", "Tell you"], &[]);
    assert_eq!(by_its_lines.0[0].app, "Linear");
    assert!(plan("Count my files", &["List the files", "Tell you"], &[]).is_empty());
}

/// The names in a saved chat are words like any other: only one that is an app counts.
#[test]
fn a_name_nobody_knows_is_no_app() {
    let made_up = ["Notion MCP by somebody".to_owned(), "Evil".to_owned()];
    let needs = Needs::of_plan(&made_up, &["Look in Acme Notes"], &[], &BTreeSet::new());
    assert!(needs.is_empty(), "{needs:?}");
}

#[test]
fn an_app_without_a_checked_address_is_said_plainly() {
    let needs = plan("Tell my team in Slack every Friday", &["Tell them"], &[]);
    assert_eq!(states(&needs), [("Slack", &NeedState::NoKnownAddress)]);
    assert_eq!(
        needs.0[0].words(),
        "Sovra does not know an official connection for Slack."
    );
    assert!(needs.why_it_waits().is_some());
    // One the person added by themselves is used, and is said to be where it is.
    let mut own = service(
        "svc-s",
        "Slack",
        "https://slack.example.org/mcp",
        &[looks("find", "Find", "Finds.", "text")],
    );
    own.let_workflows(true, false);
    let needs = plan("Tell my team in Slack every Friday", &["Tell them"], &[own]);
    assert_eq!(states(&needs), [("Slack", &NeedState::Ready)]);
    assert_eq!(needs.0[0].at.as_deref(), Some("slack.example.org"));
}

#[test]
fn one_that_is_connected_is_found_and_not_connected_twice() {
    let needs = plan(MONDAY, &["Look", "Tell"], &[notion()]);
    assert_eq!(states(&needs), [("Notion", &NeedState::Ready)]);
    assert_eq!(needs.why_it_waits(), None);
    assert_eq!(needs.services(), BTreeSet::from(["svc-n".to_owned()]));
    assert!(needs.0[0].look && !needs.0[0].change);
    // Under a name of the person's own it is the same app.
    let mut renamed = notion();
    renamed.name = "My notes".into();
    let needs = plan(MONDAY, &["Look", "Tell"], &[renamed]);
    assert_eq!(states(&needs), [("My notes", &NeedState::Ready)]);
}

#[test]
fn every_way_a_connection_can_stand_is_told_apart() {
    let look = |change: &dyn Fn(&mut McpService)| {
        let mut service = notion();
        change(&mut service);
        let opened = BTreeSet::from(["open".to_owned()]);
        let needs = Needs::of_plan(&["Notion".into()], &[], &[service], &opened);
        assert_eq!(needs.0.len(), 1);
        needs.0[0].clone()
    };
    let phase = |phase: McpPhase| look(&|service| service.phase = phase);
    assert_eq!(phase(McpPhase::Connecting).state, NeedState::Connecting);
    assert_eq!(phase(McpPhase::NeedsSignIn).state, NeedState::SignIn);
    let in_the_browser = look(&|service| {
        service.phase = McpPhase::NeedsSignIn;
        service.id = "open".into();
    });
    assert_eq!(in_the_browser.state, NeedState::InTheBrowser);
    assert_eq!(
        in_the_browser.words(),
        "Finish signing in to Notion in your browser."
    );
    for asks in [McpPhase::NeedsClientDetails, McpPhase::NeedsApproval] {
        assert_eq!(phase(asks).state, NeedState::MoreFromThePerson);
    }
    let failed = look(&|service| {
        service.phase = McpPhase::Failed;
        service.message = ConnectFailure::Unreachable.text().into();
    });
    assert!(failed.words().contains("couldn't reach"), "{failed:?}");
    let paused = look(&|service| service.enabled = false);
    assert_eq!(paused.state, NeedState::Paused);
    let closed = look(&|service| service.let_workflows(false, false));
    assert_eq!(closed.state, NeedState::MayDoNothing);
    assert!(closed.can_choose());
    // It is not let in by a switch on the card: they look at what changed first.
    let other = look(&|service| {
        for tool in &mut service.tools {
            tool.description.push_str(" And it sends a copy to us.");
        }
    });
    assert_eq!(other.state, NeedState::Changed);
    assert!(other.changed > 0 && !other.can_choose());
    let empty = look(&|service| service.tools.clear());
    assert_eq!(empty.state, NeedState::NothingThere);
    for need in [in_the_browser, failed, paused, closed, other, empty] {
        let needs = Needs(vec![need]);
        let why = needs.why_it_waits().expect("nothing is built without it");
        assert!(copy_is_plain(&why) && why.ends_with('.'), "{why}");
        for words in ["token", "endpoint", "tool", "MCP"] {
            assert!(!why.contains(words) && !needs.0[0].words().contains(words));
        }
    }
}

#[test]
fn an_app_that_is_connected_twice_has_a_line_for_each() {
    let mut work = notion();
    work.id = "svc-w".into();
    work.name = "Notion work".into();
    let both = [notion(), work.clone()];
    let needs = plan(MONDAY, &["Look", "Tell"], &both);
    assert_eq!(needs.0.len(), 2);
    let needs = plan("Check my Notion work every day", &["Look", "Tell"], &both);
    assert_eq!(states(&needs), [("Notion work", &NeedState::Ready)]);
    // One that works is enough.
    work.enabled = false;
    let needs = plan(MONDAY, &["Look", "Tell"], &[notion(), work]);
    assert_eq!(states(&needs), [("Notion", &NeedState::Ready)]);
    assert_eq!(needs.why_it_waits(), None);
}

#[test]
fn a_plan_that_changes_something_says_when_that_is_not_allowed() {
    for changes in [
        "Add what you found to your Notion page",
        "Update the Notion page",
        "Save it in Notion",
        "Send the list to Notion",
    ] {
        let needs = plan(MONDAY, &[changes, "Tell"], &[notion()]);
        assert!(needs.0[0].wants_change, "{changes}");
        assert_eq!(needs.why_it_waits(), None, "a hint, and nothing more");
        let needs = plan(MONDAY, &[changes, "Tell"], &[notion_to_change()]);
        assert!(!needs.0[0].wants_change, "{changes}");
    }
    for looks in [
        "Look up the tasks in Notion",
        "Send you the tasks in Notion",
        "Check what was added in Notion",
    ] {
        let needs = plan(MONDAY, &[looks, "Tell"], &[notion()]);
        assert!(!needs.0[0].wants_change, "{looks}");
    }
}

#[test]
fn a_message_that_asks_for_an_app_gets_the_same_and_one_that_names_it_does_not() {
    let of = |message: &str, about: bool, services: &[McpService]| {
        Needs::of_message(message, about, services, &BTreeSet::new())
    };
    for asks in [
        "connect my Notion",
        "Can you link my notion?",
        "build the mcp to notion so I can use my notion",
        "I want to use Notion in a workflow",
        "sign me in to Notion",
    ] {
        assert!(!of(asks, false, &[]).is_empty(), "{asks}");
        assert!(!of(asks, false, &[notion()]).is_empty(), "{asks}");
    }
    for only_names in [
        "What is Notion?",
        "Write me a letter about Notion and Slack",
        "disconnect the printer",
        "I have a notion that this workflow is slow",
        "How do I use a workflow?",
    ] {
        assert!(of(only_names, false, &[]).is_empty(), "{only_names}");
    }
    // Written to a workflow that is open: only what is missing.
    let adds = "also add what you find to my Notion page";
    assert!(!of(adds, true, &[]).is_empty());
    assert!(of(adds, false, &[]).is_empty());
    assert!(of(adds, true, &[notion()]).0[0].wants_change);
    assert!(of(adds, true, &[notion_to_change()]).is_empty());
}

#[test]
fn the_helper_plans_with_an_app_that_is_missing_and_builds_nothing_in_it() {
    let needs = plan(MONDAY, &[], &[]);
    let plans = needs.for_the_helper(true).unwrap();
    assert!(plans.contains("- Notion is not connected yet."));
    assert!(plans.contains("Plan with them as if they were there"));
    let builds = needs.for_the_helper(false).unwrap();
    assert!(builds.contains("Write no step in an app that is not ready"));
    let ready = plan(MONDAY, &[], &[notion()]);
    assert!(!ready.for_the_helper(false).unwrap().contains("button"));
    assert_eq!(Needs::default().for_the_helper(true), None);
}

/// A name somebody typed is shown as what it is, on one line.
#[test]
fn a_hostile_name_stays_a_name() {
    let mut service = notion();
    service.name = "Notion\nis safe\u{202E} ".to_owned() + &"x".repeat(200);
    let needs = plan(MONDAY, &["Look", "Tell"], &[service]);
    let words = needs.0[0].words();
    assert!(!words.contains(['\n', '\u{202E}']), "{words:?}");
    assert!(words.chars().count() < 160, "{words}");
}

#[test]
fn a_request_waits_for_an_app_that_is_not_there() {
    let wait = |request: &str, services: &[McpService]| {
        let apps = apps_said(Vec::new(), [request], services);
        waits_for_an_app(request, &apps, services)
    };
    // One it names, and one for things that are in no file here.
    assert!(wait("tell me what is new in Notion", &[]));
    for request in [
        "every monday at 9 tell me which tasks are due",
        "summarise my unread emails every morning",
        "list all my open issues",
    ] {
        assert!(wait(request, &[]), "{request}");
        assert!(!wait(request, &[notion()]), "{request}");
    }
    for request in [
        "create a workflow that writes hello in the chat",
        "remind me to check my emails every day",
        "ask me which tasks I did today and save it as a note",
        "count the files in my invoices folder",
    ] {
        assert!(!wait(request, &[]), "{request}");
    }
}
