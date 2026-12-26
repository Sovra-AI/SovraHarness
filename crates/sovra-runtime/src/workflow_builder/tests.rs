//! The helper's port over the real workflow desk, with nothing behind the
//! desk but memory.

use std::time::Duration;

use async_channel::Receiver;
use sovra_core::Event;
use sovra_core::workflow_builder::Plan;
use sovra_core::workflow_desk::{
    DeskCommand, DeskEvent, MAX_PROPOSALS, PersonAt, Proposer, WorkflowView,
};
use sovra_core::workflows::{
    ActionName, AskKind, AskStep, DoStep, FindingKind, Input, OnExpiry, Part, Reference,
    SequenceRef, Slot, StartTime, Step, StepId, Template, Value, When, Who, Widening,
};

use super::*;
use crate::artifacts::ArtifactRuntime;
use crate::workflow_desk::WorkflowDesk;

const CHAT: &str = "chat-1";

struct Fixture {
    desk: WorkflowDesk,
    builders: ChatBuilders,
    events: Receiver<Event>,
    _folder: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (sender, events) = async_channel::unbounded();
        let artifacts = ArtifactRuntime::new(None, sender.clone(), folder.path().into(), None);
        let (turned_off, _nobody_listens) = async_channel::unbounded();
        let desk = WorkflowDesk::start(
            None,
            artifacts,
            None,
            true,
            crate::workflow_desk::DeskTells {
                events: sender,
                turned_off,
                shortcuts: crate::workflow_desk::ShortcutLink::pair().1,
            },
            &tokio::runtime::Handle::current(),
        );
        let builders = ChatBuilders::new(desk.reader());
        Self {
            desk,
            builders,
            events,
            _folder: folder,
        }
    }

    /// The person sends a message in the chat: a new turn.
    fn person_writes(&self) -> Arc<dyn WorkflowBuilder> {
        self.builders.turn(CHAT)
    }

    /// The person does something on the Workflows page, and the screens are
    /// told how it went.
    async fn person(&self, command: DeskCommand) -> DeskEvent {
        // Whatever the helper's asks already told the screens is not the
        // answer to this.
        while self.events.try_recv().is_ok() {}
        self.desk.send(command);
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), self.events.recv())
                .await
                .expect("the desk answers")
                .expect("the desk is running");
            if let Event::WorkflowDesk(event) = event {
                return event;
            }
        }
    }

    /// A try of the workflow as it is ended and worked, as whatever runs
    /// workflows would tell the desk. A workflow is turned on only after one.
    async fn tried(&self, view: &WorkflowView) {
        self.desk
            .reader()
            .tried(
                &view.id,
                sovra_core::workflow_desk::Tried::new(
                    view.hash,
                    sovra_core::Timestamp(7),
                    true,
                    None,
                ),
            )
            .await
            .expect("the desk takes the news of a try");
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), self.events.recv())
                .await
                .expect("the desk notes the try")
                .expect("the desk is running");
            if matches!(event, Event::WorkflowDesk(DeskEvent::Tried { .. })) {
                return;
            }
        }
    }

    /// The workflow as the Workflows page would open it.
    async fn open(&self, id: &WorkflowId) -> Box<WorkflowView> {
        match self.person(DeskCommand::Open { id: id.clone() }).await {
            DeskEvent::Opened { view } => view,
            other => panic!("opened: {other:?}"),
        }
    }
}

fn plan() -> BuilderRequest {
    let lines = [
        "Every weekday at nine, look in your invoices folder",
        "Tell you how many invoices are there",
        "Ask before moving anything",
    ]
    .map(str::to_owned);
    BuilderRequest::Plan(Plan::checked(&lines, &[]).expect("three lines are a plan"))
}

fn create(name: &str) -> BuilderRequest {
    BuilderRequest::Create {
        name: name.to_owned(),
        description: "Counts the invoices in a folder.".to_owned(),
    }
}

/// Plans in one turn and makes the workflow in the next, as a helper must.
async fn made(fixture: &Fixture) -> (Arc<dyn WorkflowBuilder>, Box<WorkflowView>) {
    assert_eq!(
        fixture.person_writes().ask(plan()).await,
        BuilderAnswer::PlanNoted
    );
    let turn = fixture.person_writes();
    let BuilderAnswer::Created { view } = turn.ask(create("Count my invoices")).await else {
        panic!("a planned workflow is made once the person has answered");
    };
    (turn, view)
}

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn act(id: &str, action: &str, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(id),
        action: ActionName::from(action),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect(),
    })
}

fn add(index: usize, step: Step) -> Edit {
    Edit::AddStep {
        at: Slot::new(SequenceRef::Top, index),
        step,
    }
}

/// A folder as this computer writes one in full.
fn folder(name: &str) -> String {
    if cfg!(windows) {
        format!("C:\\Users\\Sam\\{name}")
    } else {
        format!("/home/sam/{name}")
    }
}

fn list(in_folder: Input) -> Step {
    act("list", "files.list", &[("folder", in_folder)])
}

fn tell() -> Step {
    act(
        "tell",
        "notify.show",
        &[
            ("title", text("Invoices")),
            (
                "text",
                Input::Template(Template(vec![
                    Part::Text("There are ".into()),
                    Part::From(Reference::new("list", ["count"])),
                    Part::Text(" invoices.".into()),
                ])),
            ),
        ],
    )
}

/// A move that replaces what is there: it cannot be undone.
fn replace() -> Step {
    act(
        "move",
        "files.move",
        &[
            ("file", text("invoice.pdf")),
            ("from", text(&folder("Invoices"))),
            ("into", text(&folder("Paid"))),
            ("replace", Input::Value(Value::YesNo(true))),
        ],
    )
}

fn ask_first() -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from("ask"),
        question: Template::plain("Move invoice.pdf into Paid, replacing the one there?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 1_800_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn edit(view: &WorkflowView, edits: Vec<Edit>) -> BuilderRequest {
    BuilderRequest::Edit {
        workflow: view.id.clone(),
        edits,
    }
}

// ---------------------------------------------------------------------------
// Plan before build
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_workflow_is_made_only_in_a_turn_after_its_plan() {
    let fixture = Fixture::new();

    // No plan: nothing is made.
    let first = fixture.person_writes();
    let BuilderAnswer::Refused(refused) = first.ask(create("Too soon")).await else {
        panic!("there is no plan yet");
    };
    assert!(refused.reasons[0].contains("has not been shown a plan"));
    assert!(refused.fix.is_some_and(|fix| fix.contains("workflow_plan")));

    // A plan, and a try in the same turn: the person has not answered.
    assert_eq!(first.ask(plan()).await, BuilderAnswer::PlanNoted);
    let BuilderAnswer::Refused(refused) = first.ask(create("Too soon")).await else {
        panic!("the person has not answered the plan");
    };
    assert!(refused.reasons[0].contains("has not answered since"));

    // A message in another chat is not an answer in this one.
    let elsewhere = fixture.builders.turn("chat-2");
    assert!(matches!(
        elsewhere.ask(create("Too soon")).await,
        BuilderAnswer::Refused(_)
    ));
    let BuilderAnswer::Listed { workflows } = first.ask(BuilderRequest::List).await else {
        panic!("listed");
    };
    assert_eq!(workflows, Vec::new(), "nothing was made by any of that");

    // The person answers: now it is made, off, and marked as the helper's.
    let second = fixture.person_writes();
    let BuilderAnswer::Created { view } = second.ask(create("Count my invoices")).await else {
        panic!("made once the person has answered");
    };
    assert_eq!(view.definition.title, "Count my invoices");
    assert!(!view.on && view.in_use.is_none() && view.helper_built);
    assert!(view.definition.steps.is_empty(), "an empty draft");

    // One plan makes one workflow, in this turn or any other.
    for turn in [&second, &first, &fixture.person_writes()] {
        assert!(matches!(
            turn.ask(create("Another")).await,
            BuilderAnswer::Refused(_)
        ));
    }
    let BuilderAnswer::Listed { workflows } = second.ask(BuilderRequest::List).await else {
        panic!("listed");
    };
    assert_eq!(workflows.len(), 1);
    fixture.desk.stop().await;
}

#[tokio::test]
async fn the_chats_remembered_are_bounded_and_a_forgotten_one_plans_again() {
    let fixture = Fixture::new();
    let oldest = fixture.builders.turn("chat-0");
    assert_eq!(oldest.ask(plan()).await, BuilderAnswer::PlanNoted);
    for chat in 1..=MAX_PLANS_KEPT {
        let turn = fixture.builders.turn(&format!("chat-{chat}"));
        assert_eq!(turn.ask(plan()).await, BuilderAnswer::PlanNoted);
    }
    assert_eq!(
        fixture.builders.shared.plans.lock().unwrap().len(),
        MAX_PLANS_KEPT
    );
    let BuilderAnswer::Refused(refused) = fixture.builders.turn("chat-0").ask(create("Old")).await
    else {
        panic!("the oldest plan was forgotten");
    };
    assert!(refused.reasons[0].contains("has not been shown a plan"));
    // The newest is still there.
    let newest = format!("chat-{MAX_PLANS_KEPT}");
    assert!(matches!(
        fixture.builders.turn(&newest).ask(create("New")).await,
        BuilderAnswer::Created { .. }
    ));
    fixture.desk.stop().await;
}

// ---------------------------------------------------------------------------
// Building
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_draft_is_built_in_small_edits_through_a_refusal_to_ready() {
    let fixture = Fixture::new();
    let (turn, view) = made(&fixture).await;
    assert!(!view.report.is_ready(), "an empty workflow is not ready");

    // A first change: when it starts, and two steps. It was never turned on,
    // so it is made at once, and says what it newly lets the workflow do.
    let BuilderAnswer::Applied { view, widened } = turn
        .ask(edit(
            &view,
            vec![
                Edit::SetWhen {
                    when: When::AtATime {
                        cadence: StartTime::Weekdays { hour: 9, minute: 0 },
                    },
                },
                add(0, list(text(&folder("Invoices")))),
                add(1, tell()),
            ],
        ))
        .await
    else {
        panic!("a draft is built without waiting");
    };
    assert_eq!(view.definition.steps.len(), 2);
    assert!(
        widened
            .iter()
            .any(|widening| widening.words.contains(&folder("Invoices"))),
        "the folder it can now read is said in full: {widened:?}"
    );
    // Nothing is left to fix. What is left is the person's: to try it.
    assert!(view.report.is_ready());
    assert_eq!(
        view.turn_on_words(),
        [sovra_core::workflow_desk::TRY_IT_FIRST]
    );

    // A step that cannot be undone, with no question before it: refused in
    // the engine's words, with the fix, and nothing is changed.
    let BuilderAnswer::Refused(refused) = turn.ask(edit(&view, vec![add(2, replace())])).await
    else {
        panic!("a step that cannot be undone needs its question");
    };
    assert_eq!(refused.edit, None, "the result is what was refused");
    assert!(
        refused.reasons[0].contains("cannot be undone")
            && refused.reasons[0].contains("yes-or-no question directly before it")
    );
    assert_eq!(
        refused.fix.as_deref(),
        Some("Put a yes-or-no question directly before the new step \"move\".")
    );
    assert_eq!(fixture.open(&view.id).await.hash, view.hash);

    // The fix, as the reason said: the question and the step together.
    let BuilderAnswer::Applied { view, .. } = turn
        .ask(edit(&view, vec![add(2, ask_first()), add(3, replace())]))
        .await
    else {
        panic!("the question and the step are accepted together");
    };
    assert_eq!(view.definition.steps.len(), 4);
    assert!(
        view.report.is_ready(),
        "the checker calls it ready: {:?}",
        view.report.findings
    );
    // What is left is the person's: to try it, and then to turn it on.
    assert_eq!(
        view.turn_on_words(),
        [sovra_core::workflow_desk::TRY_IT_FIRST]
    );
    // It is still off: building it turned nothing on.
    assert!(!view.on && view.in_use.is_none() && view.helper_built);
    let saved = fixture.open(&view.id).await;
    assert_eq!(
        saved.hash, view.hash,
        "what the helper was told is what is saved"
    );
    fixture.desk.stop().await;
}

#[tokio::test]
async fn a_folder_given_by_a_bare_name_is_refused_and_a_blank_is_taken() {
    let fixture = Fixture::new();
    let (turn, view) = made(&fixture).await;
    // The list of actions the desk decides with is the one the port checks
    // a place against.
    let why = fixture
        .desk
        .reader()
        .catalogue()
        .get(&ActionName::from("files.list"))
        .expect("listing files is built in")
        .inputs["folder"]
        .refuses(&Value::text("Invoices"))
        .expect("the engine refuses a bare name");

    // In a new step.
    let BuilderAnswer::Refused(refused) = turn
        .ask(edit(&view, vec![add(0, list(text("Invoices")))]))
        .await
    else {
        panic!("a folder that is not a full location is refused");
    };
    assert_eq!(
        refused.reasons,
        [format!(
            "The step \"list\" cannot use what it is given for \"folder\": {why}."
        )]
    );
    assert_eq!(refused.edit, Some(0));
    assert!(
        refused
            .fix
            .is_some_and(|fix| fix.contains("leave it blank with a question"))
    );
    assert_eq!(
        fixture.open(&view.id).await.hash,
        view.hash,
        "nothing changed"
    );

    // Left blank, with the question: taken, and reported as still to fill in.
    let ask = Input::Blank {
        ask: "Which folder holds your invoices?".into(),
    };
    let BuilderAnswer::Applied { view, .. } = turn.ask(edit(&view, vec![add(0, list(ask))])).await
    else {
        panic!("a blank is accepted");
    };
    assert!(
        view.report
            .findings
            .iter()
            .any(|finding| finding.kind == FindingKind::Blank)
    );
    assert!(!view.report.is_ready());

    // Filling the blank of the step that is now there is held to the same.
    let fill = |location: &str| Edit::SetInput {
        step: StepId::from("list"),
        input: "folder".into(),
        give: text(location),
    };
    let BuilderAnswer::Refused(refused) = turn.ask(edit(&view, vec![fill("Invoices")])).await
    else {
        panic!("a bare name is refused for a step that is already there");
    };
    assert!(refused.reasons[0].ends_with(&format!("{why}.")));
    assert_eq!(
        fixture.open(&view.id).await.hash,
        view.hash,
        "nothing changed"
    );
    let BuilderAnswer::Applied { view, .. } =
        turn.ask(edit(&view, vec![fill(&folder("Invoices"))])).await
    else {
        panic!("the full location the person named is taken");
    };
    assert!(view.report.is_ready());

    // A workflow that is not there is said plainly.
    let nowhere = BuilderRequest::Edit {
        workflow: WorkflowId::from("art-0-0"),
        edits: vec![fill("Invoices")],
    };
    assert!(matches!(
        turn.ask(nowhere).await,
        BuilderAnswer::Failed { .. }
    ));
    fixture.desk.stop().await;
}

// ---------------------------------------------------------------------------
// A workflow the person has turned on
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_change_that_lets_a_workflow_that_is_on_do_more_waits_for_the_person() {
    let fixture = Fixture::new();
    let DeskEvent::Created { view, .. } = fixture
        .person(DeskCommand::CreateDraft {
            request_id: 1,
            title: "Say hello".into(),
            description: String::new(),
            by: Proposer::Person,
        })
        .await
    else {
        panic!("the person makes a workflow");
    };
    let DeskEvent::Changed { view, .. } = fixture
        .person(DeskCommand::ApplyEdits {
            id: view.id.clone(),
            edits: vec![add(0, act("hello", "chat.say", &[("text", text("Hello"))]))],
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        })
        .await
    else {
        panic!("the person adds a step");
    };
    fixture.tried(&view).await;
    let DeskEvent::TurnedOn { view: on } = fixture
        .person(DeskCommand::TurnOn {
            id: view.id.clone(),
            seen: view.hash,
            by: PersonAt::ThisComputer,
        })
        .await
    else {
        panic!("the person turns it on");
    };
    assert!(on.on);

    // The helper proposes a step that lets it do more. Nothing is changed.
    let turn = fixture.person_writes();
    let widening = || add(1, tell_plainly());
    let BuilderAnswer::WaitingForPerson { view: waiting } =
        turn.ask(edit(&on, vec![widening()])).await
    else {
        panic!("a widening change to a workflow that is on waits");
    };
    assert_eq!(waiting.hash, on.hash);
    assert_eq!(waiting.definition, on.definition);
    assert_eq!(waiting.proposals.len(), 1);
    assert_ne!(waiting.proposals[0].widens, [] as [Widening; 0]);
    let saved = fixture.open(&on.id).await;
    assert_eq!(saved.hash, on.hash, "the saved workflow is as it was");
    assert!(
        saved.on
            && saved
                .in_use
                .as_ref()
                .is_some_and(|used| used.hash == on.hash)
    );

    // Sending it again cannot make it happen: it waits again, and after
    // the most that may wait it is refused. The workflow never changes.
    for _ in 1..MAX_PROPOSALS {
        assert!(matches!(
            turn.ask(edit(&on, vec![widening()])).await,
            BuilderAnswer::WaitingForPerson { .. }
        ));
    }
    let BuilderAnswer::Refused(refused) = turn.ask(edit(&on, vec![widening()])).await else {
        panic!("no more may wait");
    };
    assert!(refused.reasons[0].contains("already waiting"));
    assert_eq!(fixture.open(&on.id).await.hash, on.hash);

    // A change that lets it do nothing new is made, on or not.
    let rename = Edit::Rename {
        title: Some("Greet me".into()),
        description: None,
    };
    let BuilderAnswer::Applied { view, widened } = turn.ask(edit(&on, vec![rename])).await else {
        panic!("a harmless change is made");
    };
    assert_eq!(widened, Vec::new());
    assert_eq!(view.definition.title, "Greet me");
    fixture.desk.stop().await;
}

fn tell_plainly() -> Step {
    act(
        "tell",
        "notify.show",
        &[("title", text("Done")), ("text", text("It is done"))],
    )
}

// ---------------------------------------------------------------------------
// Who is given the tools
// ---------------------------------------------------------------------------

#[test]
fn the_tools_go_with_the_skill_in_the_persons_own_attended_chat() {
    let on = SkillCatalog::default();
    assert!(
        on.find(SKILL)
            .is_some_and(|skill| skill.builtin && skill.title == "Automate a task"),
        "the built-in skill is the switch"
    );
    assert!(offered("chat-1", &on, false));
    // A task that runs by itself, and a chat that comes over a phone service.
    assert!(!offered("chat-1", &on, true));
    assert!(!offered("whatsapp:1234", &on, false));
    assert!(!offered(
        &sovra_core::connections::telegram_session_id("42"),
        &on,
        false
    ));

    // Switched off, nobody has them.
    let mut skills = on.skills().to_vec();
    for skill in &mut skills {
        if skill.name == SKILL {
            skill.enabled = false;
        }
    }
    let off = SkillCatalog::new(skills).expect("the same skills, one switched off");
    assert!(!offered("chat-1", &off, false));

    // A skill someone wrote under that name is not the switch.
    let mut skills: Vec<_> = on
        .skills()
        .iter()
        .filter(|skill| skill.name != SKILL)
        .cloned()
        .collect();
    let mut mine = on.find("read-files").expect("a built-in procedure").clone();
    mine.name = SKILL.into();
    mine.title = "My workflows".into();
    mine.builtin = false;
    mine.aliases.clear();
    skills.push(mine);
    if let Ok(theirs) = SkillCatalog::new(skills) {
        assert!(!offered("chat-1", &theirs, false));
    }
}
