//! Pictures of the workflow board, drawn off screen from made-up workflows and
//! never from anybody's own. They are how its look is judged: nothing here
//! opens a window or moves a pointer.
//!
//! `SOVRA_WORKFLOW_VISUAL_OUTPUT=/a/folder cargo run -p sovra-ui --example
//! workflow_board_visual [part of a name]`

#[path = "../src/assets.rs"]
mod assets;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, px, size};
use sovra_core::mcp::{McpPhase, McpService, McpState, parse_tool_list, service_id_for};
use sovra_core::models::InterfaceScale;
use sovra_core::workflows::{
    ANSWER, ActionCatalogue, AskKind, AskStep, BuiltinAction, Comparison, Definition, DoStep, Edit,
    Gave, IfStep, Input, NO, OnExpiry, Reference, SequenceRef, Slot, Step, StepId, StepState,
    StepView, Template, Value, Who, WorkflowId, YES, apply_edits, check, connected_name,
    readable_answer,
};
use sovra_core::{LocalZone, Timestamp};
use sovra_ui::design;
use sovra_ui::workflow_panel::{
    BoardView, EditorSubject, Fresh, RunOnBoard, StepEditor, WorkflowApps, board::lay_out,
};

type Drawn<T> = Result<T, Box<dyn std::error::Error>>;

const NOTION: &str = "https://mcp.notion.com/mcp";
/// Monday 28 December 2026, 9:01.
const NOW: i64 = 1_798_448_460_000;

fn notion() -> McpService {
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

fn id(name: &str) -> StepId {
    StepId::from(name)
}

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn act(name: &str, action: BuiltinAction, inputs: &[(&str, Input)]) -> Step {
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
fn weekly() -> Vec<Step> {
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
            id: id("which"),
            left: Reference::new("ask", [ANSWER]),
            test: Comparison::Equals { value: text(YES) },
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
        }),
    ]
}

fn built(steps: Vec<Step>, catalogue: &ActionCatalogue) -> Drawn<Definition> {
    let edits: Vec<Edit> = steps
        .into_iter()
        .enumerate()
        .map(|(index, step)| Edit::AddStep {
            at: Slot::new(SequenceRef::Top, index),
            step,
        })
        .collect();
    let draft = Definition::draft(WorkflowId::from("weekly"), "Weekly tasks check-in");
    if edits.is_empty() {
        return Ok(draft);
    }
    Ok(apply_edits(&draft, &edits, catalogue)
        .map_err(|refused| format!("{refused:?}"))?
        .definition)
}

struct Stage {
    window: AnyWindowHandle,
    board: Entity<BoardView>,
    editor: Entity<StepEditor>,
}

/// How each step of a run stands, in reading order.
fn ran(definition: &Definition, states: &[(&str, StepState)], answer: bool) -> Vec<StepView> {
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

fn frames(cx: &mut HeadlessAppContext, window: AnyWindowHandle) -> Drawn<()> {
    for _ in 0..4 {
        cx.advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))?;
    }
    Ok(())
}

fn capture(cx: &mut HeadlessAppContext, stage: &Stage, path: &Path) -> Drawn<()> {
    frames(cx, stage.window)?;
    let image = cx.capture_screenshot(stage.window)?;
    image.save(path)?;
    Ok(())
}

#[expect(
    clippy::disallowed_methods,
    reason = "opt-in pictures read only the folder they are to be written to"
)]
fn output() -> Drawn<PathBuf> {
    let output = PathBuf::from(std::env::var("SOVRA_WORKFLOW_VISUAL_OUTPUT")?);
    std::fs::create_dir_all(&output)?;
    Ok(output)
}

fn main() -> Drawn<()> {
    let output = output()?;
    let only = std::env::args().nth(1).unwrap_or_default();
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let apps = Rc::new(WorkflowApps::with(&McpState {
        services: vec![notion()],
        ..McpState::default()
    }));
    let definition = built(weekly(), apps.actions())?;
    for (name, width, height, scale) in [
        ("normal", 760., 940., 100),
        ("narrow", 400., 900., 100),
        ("double", 640., 1200., 200),
    ] {
        for (theme, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
            for state in [
                "plain", "picker", "say", "ask", "start", "running", "turn", "done", "empty",
            ] {
                let file = format!("board-{name}-{theme}-{state}");
                if !file.contains(&only) {
                    continue;
                }
                let mut cx = HeadlessAppContext::with_platform(
                    text_system.clone(),
                    Arc::new(assets::Assets),
                    gpui_kit::platform::current_headless_renderer,
                );
                let (client, _commands, _events) = sovra_runtime::Client::loopback();
                cx.update(|cx| {
                    sovra_ui::init(client, cx);
                    Theme::change(mode, None, cx);
                    design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                });
                let shown = if state == "empty" {
                    built(Vec::new(), apps.actions())?
                } else {
                    definition.clone()
                };
                let report = check(&shown, apps.actions());
                let mut made = None;
                let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                    let editor = cx.new(|cx| {
                        let mut editor = StepEditor::new(apps.clone(), cx);
                        editor.set_clock(LocalZone::utc(), Timestamp(NOW), cx);
                        editor.set_workflow(&shown, &report, cx);
                        editor
                    });
                    let board = cx.new(|cx| {
                        let mut board = BoardView::new(editor.clone(), window, cx);
                        board.set_board(
                            lay_out(&shown, apps.actions(), &report, &LocalZone::utc()),
                            cx,
                        );
                        board
                    });
                    made = Some((board.clone(), editor));
                    cx.new(|cx| Root::new(board, window, cx))
                })?;
                let Some((board, editor)) = made else {
                    continue;
                };
                let stage = Stage {
                    window: window.into(),
                    board,
                    editor,
                };
                frames(&mut cx, stage.window)?;
                let open = match state {
                    "picker" => Some(EditorSubject::NewStep(Slot::new(SequenceRef::Top, 1))),
                    "say" => Some(EditorSubject::Step(id("hello"))),
                    "ask" => Some(EditorSubject::Step(id("ask"))),
                    "start" => Some(EditorSubject::When),
                    _ => None,
                };
                if let Some(subject) = open {
                    cx.update(|cx| {
                        stage
                            .editor
                            .update(cx, |editor, cx| editor.edit(subject, cx));
                    });
                }
                let run = match state {
                    "running" => Some(vec![
                        ("hello", StepState::Done),
                        ("ask", StepState::Done),
                        ("which", StepState::Done),
                        ("find", StepState::Running),
                        ("fine", StepState::Skipped),
                    ]),
                    "turn" => Some(vec![
                        ("hello", StepState::Done),
                        ("ask", StepState::NeedsYou),
                    ]),
                    "done" => Some(vec![
                        ("hello", StepState::Done),
                        ("ask", StepState::Done),
                        ("which", StepState::Done),
                        ("find", StepState::Done),
                        ("tell", StepState::Done),
                        ("fine", StepState::Skipped),
                    ]),
                    _ => None,
                };
                if let Some(states) = run {
                    let steps = ran(&shown, &states, true);
                    cx.update(|cx| {
                        stage.board.update(cx, |board, cx| {
                            board.set_run(
                                Some(RunOnBoard::new(
                                    &steps,
                                    LocalZone::utc(),
                                    Rc::new(HashMap::from([(id("find"), "Notion".to_owned())])),
                                    false,
                                )),
                                cx,
                            );
                        });
                    });
                }
                if state == "plain" && name == "narrow" {
                    cx.update(|cx| {
                        stage.board.update(cx, |board, cx| {
                            board.set_fresh(HashMap::from([(id("find"), Fresh::New)]), cx);
                        });
                    });
                }
                capture(&mut cx, &stage, &output.join(format!("{file}.png")))?;
            }
        }
    }
    Ok(())
}
