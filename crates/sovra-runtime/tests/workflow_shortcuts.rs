//! Workflows under `/`, through the runtime's `Client`: how one gets its name, how the
//! screens hear of it, and that nobody but a person starts one by it.

#![allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly by design"
)]

use std::sync::{Arc, Mutex};

use sovra_core::skills::{
    Skill, SkillCatalog, SkillCommand, SkillError, SkillEvent, SkillListing, SkillStore, Standing,
    WorkflowSkill,
};
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, PersonAt, WorkflowView};
use sovra_core::workflow_runs::{WhyNot, WorkflowCommand, WorkflowEvent};
use sovra_core::workflows::DefinitionHash;
use sovra_core::{Command, Event, MemoryStore, ScheduleCommand, ScheduleEvent};
use sovra_runtime::{Client, RuntimeServices};

use crate::workflow_desk::{
    DiskStore, Events, add, change, create, every_day, pause, recv, rename, say,
    something_to_try_with, stop, wait_ready,
};

/// The skills somebody made, in memory. They can be there before Sovra starts.
#[derive(Debug, Default)]
struct OwnSkills(Mutex<Vec<Skill>>);

impl SkillStore for OwnSkills {
    fn list(&self) -> Result<SkillListing, SkillError> {
        Ok(SkillListing {
            skills: self.0.lock().unwrap().clone(),
            issues: vec![],
        })
    }
    fn save(&self, skill: &Skill) -> Result<(), SkillError> {
        *self.0.lock().unwrap() = vec![skill.clone()];
        Ok(())
    }
    fn import(&self, _: &std::path::Path) -> Result<Skill, SkillError> {
        Err(SkillError("Not in this test".into()))
    }
    fn remove(&self, name: &str) -> Result<(), SkillError> {
        self.0.lock().unwrap().retain(|skill| skill.name != name);
        Ok(())
    }
    fn resource(&self, _: &str, _: &str) -> Result<String, SkillError> {
        Err(SkillError("Not in this test".into()))
    }
}

fn own_skill(name: &str) -> Skill {
    let mut skill = SkillCatalog::default().find("read-files").unwrap().clone();
    skill.name = name.into();
    skill.title = "Somebody's skill".into();
    skill.builtin = false;
    skill.aliases.clear();
    skill
}

fn started(store: &Arc<DiskStore>, skills: &Arc<OwnSkills>) -> (Client, Events) {
    let store = Arc::clone(store);
    let memory: sovra_runtime::MemoryFactory = Box::new(move || {
        let store = Arc::clone(&store);
        Box::pin(async move { Ok(store as Arc<dyn MemoryStore>) })
    });
    let client = sovra_runtime::start_with_services(
        "9.9.9",
        sovra_core::AgentConfig::default(),
        RuntimeServices {
            memory: Some(memory),
            skills: Some(Arc::clone(skills) as Arc<dyn SkillStore>),
            workflows: Some(something_to_try_with()),
            ..RuntimeServices::default()
        },
    )
    .unwrap();
    let events = client.events();
    wait_ready(&events);
    (client, events)
}

/// The next list of shortcuts the screens are sent that `is` what is waited for.
fn shortcuts(events: &Events, is: impl Fn(&[WorkflowSkill]) -> bool) -> Vec<WorkflowSkill> {
    loop {
        if let Event::Skills(SkillEvent::Workflows(workflows)) = recv(events)
            && is(&workflows)
        {
            return workflows;
        }
    }
}

/// The version the screens were told to run.
fn told_version(told: &[WorkflowSkill], of: &WorkflowView) -> DefinitionHash {
    told.iter()
        .find(|workflow| workflow.id == of.id)
        .unwrap()
        .version
}

fn names(workflows: &[WorkflowSkill]) -> Vec<(&str, &Standing)> {
    let mut names: Vec<_> = workflows
        .iter()
        .map(|workflow| (workflow.name.as_str(), &workflow.standing))
        .collect();
    names.sort_by_key(|(name, _)| *name);
    names
}

/// A workflow of this title with one step, put to use as a press of **Run**
/// puts it to use.
fn in_use(client: &Client, events: &Events, title: &str) -> Box<WorkflowView> {
    let made = create(client, events, title);
    let ready = change(
        client,
        events,
        &made.id,
        vec![add(0, say("hello", "Hello"))],
    );
    assert!(!ready.put_to_use(), "until then its name is nobody's");
    put_to_use(client, events, &ready)
}

fn put_to_use(client: &Client, events: &Events, view: &WorkflowView) -> Box<WorkflowView> {
    desk(
        client,
        DeskCommand::PutToUse {
            id: view.id.clone(),
            seen: view.hash,
            agreed: false,
            chat: None,
            by: PersonAt::ThisComputer,
        },
    );
    loop {
        match recv(events) {
            Event::WorkflowDesk(DeskEvent::PutToUse { view: used }) if used.id == view.id => {
                return used;
            }
            Event::WorkflowDesk(DeskEvent::Refused { refusal, .. }) => panic!("{refusal:?}"),
            _ => {}
        }
    }
}

fn desk(client: &Client, command: DeskCommand) {
    client.send(Command::WorkflowDesk(command)).unwrap();
}

#[test]
fn a_workflow_that_was_put_to_use_has_a_name_and_keeps_it_over_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let store = DiskStore::at(folder.path());
    let skills = Arc::new(OwnSkills::default());
    let (client, events) = started(&store, &skills);

    let first = in_use(&client, &events, "Morning summary");
    let told = shortcuts(&events, |all| all.len() == 1);
    assert_eq!(told[0].id, first.id);
    assert_eq!(told[0].name, "morning-summary");
    assert_eq!(told[0].title, "Morning summary");
    assert_eq!(told[0].version, first.hash);
    assert_eq!(told[0].standing, Standing::On);
    assert!(!told[0].by_itself);
    // What it does stands there in the words of its own page.
    let says: Vec<String> = first.sentences.iter().map(ToString::to_string).collect();
    assert_eq!(told[0].does, says);
    assert_eq!(told[0].more, 0);

    let second = in_use(&client, &events, "Morning summary");
    let told = shortcuts(&events, |all| all.len() == 2);
    assert_eq!(
        names(&told),
        [
            ("morning-summary", &Standing::On),
            ("morning-summary-2", &Standing::On)
        ]
    );
    // And they are called what the list calls them, so nobody runs the wrong one.
    let titles: Vec<&str> = told.iter().map(|one| one.title.as_str()).collect();
    assert_eq!(titles, ["Morning summary", "Morning summary (2)"]);

    // Its name runs the workflow as it is now, and never something the person did not
    // see: a press for what it was a moment ago starts nothing.
    let changed = change(
        &client,
        &events,
        &second.id,
        vec![add(1, say("again", "Hello again"))],
    );
    assert_ne!(changed.hash, second.hash);
    let told = shortcuts(&events, |all| {
        all.iter()
            .any(|workflow| workflow.id == second.id && workflow.version == changed.hash)
    });
    let press = |press: &str, seen: DefinitionHash| {
        client
            .send(Command::Workflow(WorkflowCommand::RunNow {
                workflow: second.id.clone(),
                seen,
                press: press.into(),
                by: PersonAt::ThisComputer,
                scheduled_too: false,
                agreed: false,
                chat: None,
            }))
            .unwrap();
    };
    press("as-it-was", second.hash);
    loop {
        if let Event::Workflow(WorkflowEvent::Refused(refusal)) = recv(&events)
            && refusal.press.is_some()
        {
            assert_eq!(refusal.press.as_deref(), Some("as-it-was"));
            assert_eq!(refusal.kind, WhyNot::Changed);
            break;
        }
    }
    press("by-name", told_version(&told, &second));
    loop {
        if let Event::Workflow(WorkflowEvent::StartAnswered { press, answer, .. }) = recv(&events) {
            assert_eq!(press, "by-name");
            assert!(answer.run().is_some(), "{answer:?}");
            break;
        }
    }

    // A new title counts once the version that has it is the one in use.
    let renamed = change(
        &client,
        &events,
        &second.id,
        vec![rename("Evening summary")],
    );
    put_to_use(&client, &events, &renamed);
    let told = shortcuts(&events, |all| {
        all.iter()
            .any(|workflow| workflow.name == "evening-summary")
    });
    let evening = told
        .iter()
        .find(|workflow| workflow.id == second.id)
        .unwrap();
    assert_eq!(evening.former, ["morning-summary-2"]);

    // Being off is about starting by itself. Its name works all the same.
    let timed = change(&client, &events, &first.id, vec![every_day()]);
    assert!(timed.starts_by_itself && !timed.on);
    let told = shortcuts(&events, |all| all.iter().any(|workflow| workflow.by_itself));
    let before = names(&told)
        .into_iter()
        .map(|(name, standing)| (name.to_owned(), standing.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        before,
        [
            ("evening-summary".to_owned(), Standing::On),
            ("morning-summary".to_owned(), Standing::On)
        ]
    );
    stop(&client, &events);

    // Nobody opens Workflows after the restart, and the names are there.
    let (client, events) = started(&store, &skills);
    let told = shortcuts(&events, |all| all.len() == 2);
    let after = names(&told)
        .into_iter()
        .map(|(name, standing)| (name.to_owned(), standing.clone()))
        .collect::<Vec<_>>();
    assert_eq!(after, before);
    let evening = told
        .iter()
        .find(|workflow| workflow.id == second.id)
        .unwrap();
    assert_eq!(evening.former, ["morning-summary-2"]);

    // Deleted: its name says so for as long as Sovra is open.
    desk(
        &client,
        DeskCommand::Delete {
            id: first.id.clone(),
            by: PersonAt::ThisComputer,
        },
    );
    let told = shortcuts(&events, |all| {
        all.iter()
            .any(|workflow| workflow.standing == Standing::Deleted)
    });
    assert_eq!(
        names(&told),
        [
            ("evening-summary", &Standing::On),
            ("morning-summary", &Standing::Deleted)
        ]
    );
    stop(&client, &events);
    let (client, events) = started(&store, &skills);
    let told = shortcuts(&events, |all| !all.is_empty());
    assert_eq!(names(&told), [("evening-summary", &Standing::On)]);
    stop(&client, &events);
}

#[test]
fn a_skill_has_the_name_first_whenever_it_comes() {
    let folder = tempfile::tempdir().unwrap();
    let store = DiskStore::at(folder.path());
    let skills = Arc::new(OwnSkills::default());
    skills.save(&own_skill("weekly-plan")).unwrap();
    let (client, events) = started(&store, &skills);
    in_use(&client, &events, "Weekly plan");
    let told = shortcuts(&events, |all| all.len() == 1);
    assert_eq!(told[0].name, "weekly-plan-2");
    assert_eq!(told[0].former, [] as [String; 0]);

    // One that comes later takes the name of a workflow that has it.
    client
        .send(Command::Skills(SkillCommand::Save(Box::new(own_skill(
            "weekly-plan-2",
        )))))
        .unwrap();
    let told = shortcuts(&events, |all| all[0].name != "weekly-plan-2");
    // The first skill is gone with this store's save, so its name is free again.
    assert_eq!(told[0].name, "weekly-plan");
    assert_eq!(told[0].former, ["weekly-plan-2"]);

    // While somebody changes a skill, the workflows stay in the catalogue: a name that
    // is a workflow's is still refused as one, and not as a skill nobody knows.
    client.send(Command::Skills(SkillCommand::Refresh)).unwrap();
    while !matches!(
        recv(&events),
        Event::Skills(SkillEvent::Loaded { .. } | SkillEvent::Workflows(_))
    ) {}
    assert_eq!(refused_prompt(&client, &events, "/weekly-plan"), REFUSED);
    stop(&client, &events);
}

const REFUSED: &str = "/weekly-plan is a workflow. Only a person starts one, in Sovra on the \
                       computer or on a paired phone.";

/// What the runtime says to a message that names a workflow. No model is there, and none
/// is asked.
fn refused_prompt(client: &Client, events: &Events, prompt: &str) -> String {
    client
        .send(Command::RunPrompt {
            context: None,
            session_id: "somebodys-chat".into(),
            prompt: prompt.into(),
        })
        .unwrap();
    loop {
        match recv(events) {
            Event::AgentError { message, .. } => return message,
            Event::Workflow(event @ WorkflowEvent::StartAnswered { .. }) => {
                panic!("it ran: {event:?}")
            }
            _ => {}
        }
    }
}

/// Everything that sends words to the runtime without a person who presses: a schedule,
/// and a prompt, which is also what a message from `WhatsApp` or Telegram becomes.
#[test]
fn a_schedule_and_a_prompt_do_not_start_a_workflow() {
    let folder = tempfile::tempdir().unwrap();
    let store = DiskStore::at(folder.path());
    let (client, events) = started(&store, &Arc::default());
    in_use(&client, &events, "Weekly plan");
    shortcuts(&events, |all| all.len() == 1);

    for prompt in ["/weekly-plan", " /Weekly-Plan now"] {
        client
            .send(Command::Schedule(ScheduleCommand::Create {
                name: "Every morning".into(),
                cadence: "every day at 08:00".into(),
                prompt: prompt.into(),
                send: None,
            }))
            .unwrap();
        let said = loop {
            match recv(&events) {
                Event::Schedule(ScheduleEvent::Error(message)) => break message,
                Event::Schedule(ScheduleEvent::Snapshot { schedules, .. }) => {
                    assert!(schedules.is_empty(), "nothing is saved");
                }
                _ => {}
            }
        };
        assert_eq!(
            said,
            "This starts with the name of a workflow, and a schedule cannot run one. A workflow \
             has times of its own: open it on Workflows and choose when it starts."
        );
    }
    assert_eq!(refused_prompt(&client, &events, "/weekly-plan"), REFUSED);
    // Nothing starts a moment later either.
    pause(std::time::Duration::from_millis(300));
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, Event::Workflow(WorkflowEvent::StartAnswered { .. })),
            "{event:?}"
        );
    }
    stop(&client, &events);
}
