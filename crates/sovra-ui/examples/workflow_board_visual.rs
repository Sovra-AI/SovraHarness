//! Pictures of the workflow board, drawn off screen from made-up workflows and
//! never from anybody's own. They are how its look is judged: nothing here
//! opens a window or moves a pointer.
//!
//! `SOVRA_WORKFLOW_VISUAL_OUTPUT=/a/folder cargo run -p sovra-ui --example
//! workflow_board_visual [part of a name]`

#[path = "../src/assets.rs"]
mod assets;

#[path = "support/workflows.rs"]
mod sample;

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, px, size};
use sample::{Drawn, NOW, built, frames, id, notion, output, ran, weekly};
use sovra_core::mcp::McpState;
use sovra_core::models::InterfaceScale;
use sovra_core::workflows::{SequenceRef, Slot, StepState, check};
use sovra_core::{LocalZone, Timestamp};
use sovra_ui::design;
use sovra_ui::workflow_panel::{
    BoardView, EditorSubject, Fresh, RunOnBoard, StepEditor, WorkflowApps, board::lay_out,
};

struct Stage {
    window: AnyWindowHandle,
    board: Entity<BoardView>,
    editor: Entity<StepEditor>,
}

fn capture(cx: &mut HeadlessAppContext, stage: &Stage, path: &Path) -> Drawn<()> {
    frames(cx, stage.window)?;
    let image = cx.capture_screenshot(stage.window)?;
    image.save(path)?;
    Ok(())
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
