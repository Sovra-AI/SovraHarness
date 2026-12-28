//! What the pictures of workflows share: a made-up workflow, a made-up app and
//! a made-up run. Nothing here is anybody's own.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, HeadlessAppContext};
use sovra_core::mcp::{McpPhase, McpService, parse_tool_list, service_id_for};
use sovra_core::workflows::{
    ActionCatalogue, AskKind, AskStep, BuiltinAction, Definition, DoStep, Edit, Gave, IfStep,
    Input, NO, OnExpiry, SequenceRef, Slot, Step, StepId, StepState, StepView, Template, Value,
    Who, WorkflowId, YES, apply_edits, connected_name, readable_answer, two_paths,
};
use sovra_core::{LocalZone, Timestamp};

pub(crate) type Drawn<T> = Result<T, Box<dyn std::error::Error>>;

pub(crate) const NOTION: &str = "https://mcp.notion.com/mcp";
/// Monday 28 December 2026, 9:01.
pub(crate) const NOW: i64 = 1_798_448_460_000;

pub(crate) fn notion() -> McpService {
    let mut service = McpService {
        id: service_id_for(NOTION),
        name: "Notion".into(),
        address: NOTION.into(),
        phase: McpPhase::Connected,
        message: "Connected.".into(),
        tools: parse_tool_list(&serde_json::json!({ "tools": [
            {
                "name": "notion-search",
                "title": "Find pages",
                "description": "Searches the pages of a workspace.",
                "annotations": { "readOnlyHint": true },
                "inputSchema": { "type": "object", "required": ["query"], "properties": {
                    "query": { "type": "string", "description": "Words to look for" }
                } }
            },
            {
                "name": "notion-create-page",
                "title": "Make a page",
                "description": "Makes a new page.",
                "inputSchema": { "type": "object", "required": ["title"], "properties": {
                    "title": { "type": "string" } } }
            },
        ] })),
        ..McpService::default()
    };
    service.let_workflows(true, true);
    service
}

pub(crate) fn id(name: &str) -> StepId {
    StepId::from(name)
}

pub(crate) fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

pub(crate) fn act(name: &str, action: BuiltinAction, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: id(name),
        action: action.action_name(),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect(),
    })
}

/// The workflow of the design: a question with two answers, an app and the AI.
pub(crate) fn weekly() -> Vec<Step> {
    vec![
        act(
            "hello",
            BuiltinAction::ChatSay,
            &[("text", text("Good morning. This is your weekly check-in."))],
        ),
        Step::AskMeFirst(AskStep {
            id: id("ask"),
            question: Template::plain("Do you want me to look for tasks that are due this week?"),
            answer: AskKind::Choice {
                options: vec![YES.to_owned(), NO.to_owned()],
            },
            who: vec![Who::Me],
            expires_after_ms: 86_400_000,
            on_expiry: OnExpiry::Refuse,
        }),
        Step::If(IfStep {
            then: vec![
                Step::Do(DoStep {
                    id: id("find"),
                    action: connected_name(&service_id_for(NOTION), "notion-search"),
                    connection: None,
                    inputs: [("query".to_owned(), text("Tasks due this week"))].into(),
                }),
                act(
                    "tell",
                    BuiltinAction::ChatSay,
                    &[(
                        "text",
                        Input::Template(Template::plain("Here is what is due this week")),
                    )],
                ),
            ],
            otherwise: vec![act(
                "fine",
                BuiltinAction::ChatSay,
                &[("text", text("All right. I will ask again next Monday."))],
            )],
            ..two_paths(&id("ask"), id("which"))
        }),
    ]
}

pub(crate) fn built(steps: Vec<Step>, catalogue: &ActionCatalogue) -> Drawn<Definition> {
    let edits: Vec<Edit> = steps
        .into_iter()
        .enumerate()
        .map(|(index, step)| Edit::AddStep {
            at: Slot::new(SequenceRef::Top, index),
            step,
        })
        .collect();
    let draft = Definition::draft(WorkflowId::from("weekly"), "Check my week");
    if edits.is_empty() {
        return Ok(draft);
    }
    Ok(apply_edits(&draft, &edits, catalogue)
        .map_err(|refused| format!("{refused:?}"))?
        .definition)
}

/// How each step of a run stands, in reading order.
pub(crate) fn ran(
    definition: &Definition,
    states: &[(&str, StepState)],
    answer: bool,
) -> Vec<StepView> {
    definition
        .outline()
        .into_iter()
        .map(|row| {
            let name = row.step.id().clone();
            let state = states
                .iter()
                .find(|(step, _)| *step == name.as_str())
                .map_or(StepState::NotYet, |(_, state)| *state);
            let found = (answer && name == id("find") && state == StepState::Done).then(|| {
                readable_answer(
                    &serde_json::json!({ "results": [
                        { "id": "2f1c", "title": "Send the invoice to Acme",
                          "due": "2026-12-29", "status": "Not started" },
                        { "id": "2f1d", "title": "Book the train to Leeds",
                          "due": "2026-12-30", "status": "In progress" },
                        { "id": "2f1e", "title": "Reply to Priya about the lease",
                          "due": "2027-01-01", "status": "Not started" },
                        { "id": "2f1f", "title": "Order more printer paper",
                          "due": "2027-01-02", "status": "Not started" },
                        { "id": "2f20", "title": "Water the plants",
                          "due": "2027-01-03", "status": "Not started" },
                    ] })
                    .to_string(),
                    &LocalZone::utc(),
                    Timestamp(NOW),
                )
            });
            let said = (name == id("ask") && state == StepState::Done).then(|| Gave::Said {
                lead: "You said".to_owned(),
                words: YES.to_owned(),
            });
            StepView {
                step: name,
                number: row.number,
                depth: row.depth,
                state,
                tries: 1,
                started_at: Some(Timestamp(NOW)),
                ended_at: Some(Timestamp(NOW + 2_000)),
                would: None,
                why: None,
                exchange: None,
                gave: found.or(said),
            }
        })
        .collect()
}

pub(crate) fn frames(cx: &mut HeadlessAppContext, window: AnyWindowHandle) -> Drawn<()> {
    for _ in 0..4 {
        cx.advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))?;
    }
    Ok(())
}

#[expect(
    clippy::disallowed_methods,
    reason = "opt-in pictures read only the folder they are to be written to"
)]
pub(crate) fn output() -> Drawn<PathBuf> {
    let output = PathBuf::from(std::env::var("SOVRA_WORKFLOW_VISUAL_OUTPUT")?);
    std::fs::create_dir_all(&output)?;
    Ok(output)
}
