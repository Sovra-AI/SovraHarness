//! The update shapes below were recorded from real engines (Grok Build 1.0.97 and
//! the Claude adapter 0.115.1) and trimmed; the two build a step up differently.

use serde_json::{Value, json};

use super::*;
use crate::code::{CheckContext, Decision, PermissionMode, PermissionSet, decide, session_rules};

const ROOT: &str = "/home/ada/shop";

fn update(value: Value) -> Value {
    value
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "keeps each test call a single expression"
)]
fn calls(steps: Vec<Step>) -> CodeCall {
    match steps.as_slice() {
        [Step::Call(call)] => (**call).clone(),
        other => panic!("expected one step row, got {other:?}"),
    }
}

#[test]
fn reads_responses_requests_and_notifications_and_ignores_log_lines() {
    assert_eq!(
        parse_line(r#"{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}"#),
        Some(Incoming::Response {
            id: 3,
            result: Ok(json!({ "stopReason": "end_turn" })),
        })
    );
    assert_eq!(
        parse_line(
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}}"#
        ),
        Some(Incoming::Response {
            id: 2,
            result: Err(RpcError {
                code: -32000,
                message: "Authentication required".into(),
            }),
        })
    );
    assert_eq!(
        parse_line(
            r#"{"jsonrpc":"2.0","id":"p-1","method":"session/request_permission","params":{"a":1}}"#
        ),
        Some(Incoming::Request {
            id: json!("p-1"),
            method: "session/request_permission".into(),
            params: json!({ "a": 1 }),
        })
    );
    assert_eq!(
        parse_line(r#"{"jsonrpc":"2.0","method":"_x.ai/queue/changed","params":{}}"#),
        Some(Incoming::Notification {
            method: "_x.ai/queue/changed".into(),
            params: json!({}),
        })
    );
    assert_eq!(parse_line("A new version of Grok Build is available"), None);
    assert_eq!(parse_line("[1, 2]"), None);
    assert_eq!(parse_line(""), None);
}

#[test]
fn a_sign_in_error_is_recognised_by_code_or_words() {
    let by_code = RpcError {
        code: -32000,
        message: "nope".into(),
    };
    let by_words = RpcError {
        code: -32603,
        message: "Authentication required: run login".into(),
    };
    let other = RpcError {
        code: -32603,
        message: "Internal error".into(),
    };
    assert!(by_code.needs_sign_in());
    assert!(by_words.needs_sign_in());
    assert!(!other.needs_sign_in());
}

#[test]
fn an_internal_error_is_reported_with_the_reason_in_its_details() {
    let error = |line: &str| match parse_line(line) {
        Some(Incoming::Response {
            result: Err(error), ..
        }) => error,
        other => panic!("{other:?}"),
    };
    let broke = error(
        r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32603,"message":"Internal error","data":{"message":"API error (status 402 Payment Required): usage balance exhausted","http_status":402}}}"#,
    );
    assert!(broke.message.ends_with("usage balance exhausted"));
    assert!(broke.out_of_credit());
    assert!(!broke.needs_sign_in());
    let plain = error(
        r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32603,"message":"Internal error","data":"disk full"}}"#,
    );
    assert_eq!(plain.message, "disk full");
    assert!(!plain.out_of_credit());
    for bare in [
        r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32603,"message":"Internal error"}}"#,
        r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32603,"message":"Internal error","data":{"message":" "}}}"#,
    ] {
        assert_eq!(error(bare).message, "Internal error");
    }
}

#[test]
fn requests_are_single_lines_with_the_fields_engines_expect() {
    let new: Value = serde_json::from_str(&new_session(
        2,
        ROOT,
        &[ToolServer {
            name: "sovra".into(),
            url: "http://127.0.0.1:4100/mcp".into(),
            bearer: "secret".into(),
        }],
    ))
    .expect("json");
    assert_eq!(new["method"], "session/new");
    assert_eq!(new["params"]["cwd"], ROOT);
    assert_eq!(new["params"]["mcpServers"][0]["type"], "http");
    assert_eq!(
        new["params"]["mcpServers"][0]["headers"][0]["value"],
        "Bearer secret"
    );
    let empty: Value = serde_json::from_str(&new_session(2, ROOT, &[])).expect("json");
    assert_eq!(empty["params"]["mcpServers"], json!([]));

    let asked: Value = serde_json::from_str(&prompt(
        3,
        "s1",
        Some("Write new code in Go."),
        "Add a test",
    ))
    .expect("json");
    assert_eq!(
        asked["params"]["prompt"][0]["text"],
        "Write new code in Go."
    );
    assert_eq!(asked["params"]["prompt"][1]["text"], "Add a test");
    let plain: Value = serde_json::from_str(&prompt(3, "s1", Some("  "), "Hi")).expect("json");
    assert_eq!(plain["params"]["prompt"].as_array().map(Vec::len), Some(1));

    for line in [
        initialize(1, "1.0.0"),
        cancel("s1"),
        set_mode(4, "s1", "default"),
        set_option(5, "s1", "model", "opus"),
        permission_selected(&json!(7), "allow"),
        permission_cancelled(&json!("x")),
        unsupported(&json!(8), "fs/read_text_file"),
    ] {
        assert!(!line.contains('\n'), "{line}");
        assert!(serde_json::from_str::<Value>(&line).is_ok());
    }
    let cancelled: Value = serde_json::from_str(&cancel("s1")).expect("json");
    assert!(cancelled.get("id").is_none(), "cancel is a notification");
}

#[test]
fn reads_what_an_engine_says_about_itself_and_its_session() {
    let hello = Hello::read(&json!({
        "protocolVersion": 1,
        "agentCapabilities": {
            "loadSession": true,
            "mcpCapabilities": { "http": true, "sse": true },
            "_meta": { "x.ai/fs_notify": true },
        },
        "authMethods": [{ "id": "cached_token", "name": "cached_token" }, { "id": "grok.com" }],
    }));
    assert_eq!(hello.protocol, 1);
    assert!(hello.loads_sessions && hello.http_tools);
    assert_eq!(hello.auth_methods, ["cached_token", "grok.com"]);
    assert_eq!(hello.sign_in_methods, ["cached_token", "grok.com"]);
    // A key in the environment or a terminal the client must run is not a
    // sign-in the engine can do when asked.
    let typed = Hello::read(&json!({
        "authMethods": [
            { "id": "api-key", "type": "env_var", "vars": [{ "name": "X_API_KEY" }] },
            { "id": "tui", "type": "terminal", "args": ["login"] },
            { "id": "browser", "type": "agent", "name": "Sign in with your account" },
        ],
    }));
    assert_eq!(typed.auth_methods, ["api-key", "tui", "browser"]);
    assert_eq!(typed.sign_in_methods, ["browser"]);
    let none = Hello::read(&json!({
        "authMethods": [{ "id": "tui", "type": "terminal", "args": ["login"] }],
    }));
    assert_eq!(none.sign_in_methods, Vec::<String>::new());
    assert_eq!(Hello::read(&json!({})), Hello::default());

    let opened = Opened::read(&json!({
        "sessionId": "e18c",
        "modes": {
            "currentModeId": "auto",
            "availableModes": [{ "id": "default", "name": "Manual" }, { "id": "plan" }],
        },
        "configOptions": [
            {
                "id": "model", "name": "Model", "category": "model", "type": "select",
                "currentValue": "fable",
                "options": [
                    { "value": "opus", "name": "Opus 5.5", "description": "Everyday" },
                    { "value": "fable", "name": "Fable 5.2" },
                ],
            },
            {
                "id": "grouped", "name": "Grouped", "type": "select", "currentValue": "a",
                "options": [{ "group": "g", "name": "G", "options": [{ "value": "a", "name": "A" }] }],
            },
            { "id": "flag", "name": "Flag", "type": "boolean", "currentValue": true },
            { "id": "empty", "name": "Empty", "type": "select", "options": [] },
        ],
    }));
    assert_eq!(opened.session, "e18c");
    assert_eq!(opened.modes, ["default", "plan"]);
    assert_eq!(opened.mode.as_deref(), Some("auto"));
    assert_eq!(opened.options.len(), 2, "{:?}", opened.options);
    assert_eq!(opened.options[0].current_name(), "Fable 5.2");
    assert_eq!(opened.options[1].choices[0].value, "a");
}

#[test]
fn text_and_thinking_stream_as_they_come() {
    let mut fold = Fold::new(ROOT);
    assert_eq!(
        fold.apply(&update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "I'll" },
            "messageId": "msg_01",
        }))),
        [Step::Text("I'll".into())]
    );
    assert_eq!(
        fold.apply(&update(json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": { "type": "text", "text": "plan it" },
        }))),
        [Step::Thinking("plan it".into())]
    );
    // An image chunk, usage, commands and a maker's private update show nothing.
    for quiet in [
        json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "image" } }),
        json!({ "sessionUpdate": "usage_update", "used": 3, "size": 9 }),
        json!({ "sessionUpdate": "available_commands_update", "availableCommands": [] }),
        json!({ "sessionUpdate": "hook_run_started" }),
        json!({}),
    ] {
        assert!(fold.apply(&quiet).is_empty(), "{quiet}");
    }
}

#[test]
fn groks_write_builds_up_from_a_bare_title_to_a_finished_change() {
    let mut fold = Fold::new(ROOT);
    let first = calls(fold.apply(&update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call-1",
        "title": "write",
        "rawInput": { "file_path": "/home/ada/shop/hello.py", "content": "print(\"hi\")\n" },
    }))));
    assert_eq!(first.state, CallState::Running);
    assert_eq!(first.summary, "write");
    assert_eq!(first.kind, CallKind::Service, "no kind yet");

    let shown = calls(fold.apply(&update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call-1",
        "kind": "edit",
        "title": "Write `/home/ada/shop/hello.py`",
        "content": [{
            "type": "diff", "path": "/home/ada/shop/hello.py",
            "oldText": "", "newText": "print(\"hi\")\n",
        }],
        "locations": [{ "path": "/home/ada/shop/hello.py" }],
    }))));
    assert_eq!(shown.kind, CallKind::Change);
    assert_eq!(shown.summary, "Write hello.py");
    let change = shown.change.expect("a change");
    assert_eq!(change.path, "hello.py");
    assert!(change.created);
    assert_eq!(change.added, 1);

    let done = calls(fold.apply(&update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call-1",
        "status": "completed",
        "rawOutput": { "type": "SearchReplace" },
    }))));
    assert_eq!(done.state, CallState::Done);
    assert_eq!(done.call_id, "call-1");
    assert!(
        done.change.is_some(),
        "the change stays on the finished row"
    );
    assert_eq!(done.output, "");
}

#[test]
fn claudes_command_shows_its_command_line_and_unfenced_output() {
    let mut fold = Fold::new(ROOT);
    let pending = calls(fold.apply(&update(json!({
        "toolCallId": "toolu_1", "sessionUpdate": "tool_call", "name": "Bash",
        "rawInput": {}, "status": "pending", "title": "Terminal", "kind": "execute",
        "content": [],
    }))));
    assert_eq!(pending.kind, CallKind::Command);
    assert_eq!(pending.summary, "Terminal");

    let described = calls(fold.apply(&update(json!({
        "toolCallId": "toolu_1", "sessionUpdate": "tool_call_update",
        "rawInput": { "command": "python3  hello.py", "description": "Run hello.py" },
        "content": [{ "type": "content", "content": { "type": "text", "text": "Run hello.py" } }],
    }))));
    assert_eq!(described.summary, "Run python3 hello.py");
    assert!(
        described.output.is_empty(),
        "a description before the step runs is not output"
    );

    // A bare update changes nothing.
    let same = calls(fold.apply(&update(json!({
        "toolCallId": "toolu_1", "sessionUpdate": "tool_call_update",
    }))));
    assert_eq!(same, described);

    let done = calls(fold.apply(&update(json!({
        "toolCallId": "toolu_1", "sessionUpdate": "tool_call_update",
        "status": "completed", "rawOutput": "hi",
        "content": [{ "type": "content", "content": { "type": "text", "text": "```console\nhi\n```" } }],
    }))));
    assert_eq!(done.state, CallState::Done);
    assert_eq!(done.output, "hi");
}

#[test]
fn a_failed_step_and_an_untitled_one_still_read_plainly() {
    let mut fold = Fold::new(ROOT);
    let failed = calls(fold.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "c", "kind": "read",
        "title": "Read /home/ada/shop", "status": "failed",
        "content": [{ "type": "content", "content": { "type": "text", "text": "No such file" } }],
    }))));
    assert_eq!(failed.state, CallState::Failed);
    assert_eq!(failed.kind, CallKind::Look);
    assert_eq!(failed.summary, "Read the project folder");
    assert_eq!(failed.output, "No such file");

    let untitled = calls(fold.apply(&update(json!({
        "sessionUpdate": "tool_call", "toolCallId": "d", "kind": "edit",
    }))));
    assert_eq!(untitled.summary, "Change a file");
    assert_eq!(
        fold.apply(&json!({ "sessionUpdate": "tool_call" })),
        [] as [Step; 0]
    );
}

#[test]
fn a_plan_becomes_the_todo_list_with_one_item_in_progress() {
    let mut fold = Fold::new(ROOT);
    let steps = fold.apply(&update(json!({
        "sessionUpdate": "plan",
        "entries": [
            { "content": "Write the file", "priority": "high", "status": "completed" },
            { "content": "Run it", "priority": "medium", "status": "in_progress" },
            { "content": "Also this", "priority": "low", "status": "in_progress" },
            { "content": "  ", "status": "pending" },
            { "content": "Report", "status": "something_new" },
        ],
    })));
    let [Step::Todos(items)] = steps.as_slice() else {
        panic!("{steps:?}");
    };
    let statuses: Vec<_> = items.iter().map(|item| item.status).collect();
    assert_eq!(
        statuses,
        [
            TodoStatus::Completed,
            TodoStatus::InProgress,
            TodoStatus::Pending,
            TodoStatus::Pending,
        ]
    );
    assert!(crate::code::validate_todos(items).is_ok());
}

#[test]
fn the_engines_title_and_options_are_passed_on() {
    let mut fold = Fold::new(ROOT);
    assert_eq!(
        fold.apply(&json!({ "sessionUpdate": "session_info_update", "title": " Hello script " })),
        [Step::Title("Hello script".into())]
    );
    assert_eq!(
        fold.apply(&json!({ "sessionUpdate": "session_info_update", "updatedAt": "now" })),
        [] as [Step; 0]
    );
    let steps = fold.apply(&json!({
        "sessionUpdate": "config_option_update",
        "configOptions": [{
            "id": "effort", "name": "Effort", "type": "select", "currentValue": "high",
            "options": [{ "value": "high", "name": "High" }],
        }],
    }));
    assert!(matches!(steps.as_slice(), [Step::Options(options)] if options[0].id == "effort"));
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "keeps each test call a single expression"
)]
fn ask(fold: &mut Fold, tool: Value) -> PermissionAsk {
    fold.permission(&json!({
        "sessionId": "s1",
        "toolCall": tool,
        "options": [
            { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
            { "optionId": "always", "name": "Always allow", "kind": "allow_always" },
            { "optionId": "reject", "name": "Reject", "kind": "reject_once" },
        ],
    }))
    .expect("a permission question")
}

fn verdict(ask: &PermissionAsk, mode: PermissionMode) -> Decision {
    let rules = PermissionSet {
        rules: session_rules(crate::code::CodeAgent::for_session(mode, None), &[]),
        approvals: Vec::new(),
    };
    let context = CheckContext {
        mode,
        sandboxed: false,
        os: crate::terminal::HostOs::current(),
    };
    let mut verdict = Decision::Allow;
    for action in &ask.actions {
        match decide(&rules, action, context) {
            deny @ Decision::Deny(_) => return deny,
            asks @ Decision::Ask(_) if verdict == Decision::Allow => verdict = asks,
            _ => {}
        }
    }
    verdict
}

#[test]
fn an_edit_inside_the_project_follows_sovras_permission_setting() {
    let mut fold = Fold::new(ROOT);
    let ask = ask(
        &mut fold,
        json!({
            "toolCallId": "t1", "kind": "edit", "title": "Edit src/app.py",
            "locations": [{ "path": "/home/ada/shop/src/app.py" }],
            "content": [{ "type": "diff", "path": "/home/ada/shop/src/app.py", "oldText": "a\n", "newText": "b\n" }],
        }),
    );
    assert_eq!(ask.call.state, CallState::Asking);
    assert_eq!(
        ask.call.change.as_ref().map(|c| c.path.as_str()),
        Some("src/app.py")
    );
    assert_eq!(
        ask.actions,
        [ToolAction::Edit(ProjectPath::Inside("src/app.py".into()))]
    );
    assert!(matches!(
        verdict(&ask, PermissionMode::Manual),
        Decision::Ask(_)
    ));
    assert_eq!(verdict(&ask, PermissionMode::AcceptEdits), Decision::Allow);
    assert_eq!(verdict(&ask, PermissionMode::Auto), Decision::Allow);
    assert!(matches!(
        verdict(&ask, PermissionMode::Plan),
        Decision::Deny(_)
    ));
}

#[test]
fn an_edit_outside_the_project_asks_except_in_auto() {
    let mut fold = Fold::new(ROOT);
    let ask = ask(
        &mut fold,
        json!({
            "toolCallId": "t2", "kind": "edit", "title": "Edit ~/.zshrc",
            "locations": [{ "path": "/home/ada/.zshrc" }],
        }),
    );
    assert_eq!(
        ask.actions,
        [ToolAction::Edit(ProjectPath::Outside(
            "/home/ada/.zshrc".into()
        ))]
    );
    // Auto runs every step without asking; the careful modes still ask.
    assert_eq!(verdict(&ask, PermissionMode::Auto), Decision::Allow);
    assert_ne!(verdict(&ask, PermissionMode::AcceptEdits), Decision::Allow);
    assert_ne!(verdict(&ask, PermissionMode::Manual), Decision::Allow);
}

#[test]
fn a_command_is_judged_as_sovras_own_commands_are() {
    let mut fold = Fold::new(ROOT);
    let safe = ask(
        &mut fold,
        json!({ "toolCallId": "t3", "kind": "execute", "title": "ls", "rawInput": { "command": "ls" } }),
    );
    assert_eq!(safe.call.summary, "Run ls");
    assert_eq!(verdict(&safe, PermissionMode::Auto), Decision::Allow);
    let risky = ask(
        &mut fold,
        json!({ "toolCallId": "t4", "kind": "execute", "title": "rm", "rawInput": { "command": "sudo rm -rf /" } }),
    );
    assert_ne!(verdict(&risky, PermissionMode::Auto), Decision::Allow);
    assert!(matches!(
        verdict(&risky, PermissionMode::Manual),
        Decision::Ask(_)
    ));
}

#[test]
fn a_step_sovra_cannot_see_into_asks_in_careful_modes() {
    let mut fold = Fold::new(ROOT);
    let unknown = ask(
        &mut fold,
        json!({ "toolCallId": "t5", "kind": "other", "title": "deploy_site" }),
    );
    assert!(matches!(
        verdict(&unknown, PermissionMode::Manual),
        Decision::Ask(_)
    ));
    let nameless = ask(
        &mut fold,
        json!({ "toolCallId": "t6", "kind": "execute", "title": "Terminal" }),
    );
    assert!(matches!(
        verdict(&nameless, PermissionMode::Manual),
        Decision::Ask(_)
    ));
    let look = ask(
        &mut fold,
        json!({ "toolCallId": "t7", "kind": "read", "title": "Read notes.txt", "locations": [{ "path": "notes.txt" }] }),
    );
    assert_eq!(verdict(&look, PermissionMode::Manual), Decision::Allow);
    assert!(fold.permission(&json!({ "options": [] })).is_none());
}

#[test]
fn an_answer_picks_the_engines_matching_option() {
    let mut fold = Fold::new(ROOT);
    let full = ask(
        &mut fold,
        json!({ "toolCallId": "t8", "kind": "edit", "title": "Edit a" }),
    );
    assert_eq!(full.option(&CodeAnswer::Allow), Some("allow"));
    assert_eq!(full.option(&CodeAnswer::AllowEdits), Some("allow"));
    assert_eq!(full.option(&CodeAnswer::AllowAlways), Some("always"));
    assert_eq!(full.option(&CodeAnswer::Decline), Some("reject"));
    assert_eq!(
        full.option(&CodeAnswer::Instead("no".into())),
        Some("reject")
    );

    let once_only = fold
        .permission(&json!({
            "toolCall": { "toolCallId": "t9", "kind": "edit" },
            "options": [{ "optionId": "yes", "kind": "allow_once" }],
        }))
        .expect("ask");
    assert_eq!(once_only.option(&CodeAnswer::AllowAlways), Some("yes"));
    assert_eq!(once_only.option(&CodeAnswer::Decline), None);
}

#[test]
fn a_card_shows_asking_then_follows_the_engine_or_sovras_refusal() {
    let mut fold = Fold::new(ROOT);
    ask(
        &mut fold,
        json!({ "toolCallId": "a", "kind": "edit", "title": "Edit a.txt" }),
    );
    let asking = fold.asking("a", Some("Edits ask first")).expect("row");
    assert_eq!(asking.state, CallState::Asking);
    assert_eq!(asking.note.as_deref(), Some("Edits ask first"));
    // The engine's own updates don't take the card down while it waits.
    let still = calls(fold.apply(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "pending",
    })));
    assert_eq!(still.state, CallState::Asking);
    let allowed = fold.asking("a", None).expect("row");
    assert_eq!(allowed.state, CallState::Running);
    assert_eq!(allowed.note, None);

    ask(
        &mut fold,
        json!({ "toolCallId": "b", "kind": "edit", "title": "Edit b.txt" }),
    );
    let declined = fold.refuse("b", CallState::Declined, None).expect("row");
    assert_eq!(declined.state, CallState::Declined);
    // The engine reports the step failed once told no; the row keeps Sovra's word.
    let later = calls(fold.apply(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "b", "status": "failed",
    })));
    assert_eq!(later.state, CallState::Declined);
    assert!(fold.asking("missing", None).is_none());
}

#[test]
fn ending_a_request_settles_what_was_still_open() {
    let mut fold = Fold::new(ROOT);
    fold.apply(&json!({ "sessionUpdate": "tool_call", "toolCallId": "open", "title": "x" }));
    fold.apply(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "done", "title": "y", "status": "completed",
    }));
    let settled = fold.finish(CallState::Failed);
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].call_id, "open");
    assert_eq!(settled[0].state, CallState::Failed);
    assert_eq!(fold.finish(CallState::Failed), [] as [CodeCall; 0]);
}

#[test]
fn an_engine_cannot_grow_the_open_steps_without_bound() {
    let mut fold = Fold::new(ROOT);
    for index in 0..MAX_OPEN_CALLS {
        assert_eq!(
            fold.apply(&json!({ "sessionUpdate": "tool_call", "toolCallId": format!("c{index}") }))
                .len(),
            1
        );
    }
    assert_eq!(
        fold.apply(&json!({ "sessionUpdate": "tool_call", "toolCallId": "one-too-many" })),
        [] as [Step; 0]
    );
}

#[test]
fn stop_reasons_read_plainly() {
    assert_eq!(stop_notice(&json!({ "stopReason": "end_turn" })), None);
    assert_eq!(stop_notice(&json!({ "stopReason": "cancelled" })), None);
    assert_eq!(stop_notice(&json!({})), None);
    assert!(stop_notice(&json!({ "stopReason": "max_tokens" })).is_some());
    assert!(stop_notice(&json!({ "stopReason": "refusal" })).is_some());
}

#[test]
fn long_labels_are_clamped_and_kept_on_one_line() {
    let mut fold = Fold::new(ROOT);
    let long = calls(fold.apply(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "l", "kind": "execute",
        "rawInput": { "command": format!("echo {}\necho done", "x".repeat(500)) },
    })));
    assert_eq!(long.summary.chars().count(), MAX_SUMMARY_CHARS);
    assert!(!long.summary.contains('\n'));
    assert!(long.summary.ends_with('…'));
}

#[test]
fn a_helper_that_joins_later_is_told_what_was_said_but_not_shown_the_steps() {
    use crate::code::{CodeEntry, CodeTranscript};

    assert_eq!(recap(&CodeTranscript::default()), None);
    let entries = vec![
        CodeEntry::Prompt("Make a shop page".into()),
        CodeEntry::Reply {
            text: "Done: shop.html lists the products.".into(),
            thinking: "secret reasoning".into(),
        },
        CodeEntry::Notice {
            text: "Stopped.".into(),
            error: true,
        },
        CodeEntry::Prompt("x".repeat(5_000)),
    ];
    let transcript = CodeTranscript {
        entries,
        ..CodeTranscript::default()
    };
    let told = recap(&transcript).expect("a recap");
    assert!(told.contains("Person: Make a shop page"));
    assert!(told.contains("Helper: Done: shop.html"));
    assert!(!told.contains("secret reasoning"));
    assert!(!told.contains("Stopped."));
    assert!(told.len() < 2_000, "long messages are clamped");
    assert!(told.find("Make a shop page") < told.find("Helper: Done"));
}

#[test]
fn sovras_own_knowledge_search_reads_like_the_built_in_one_and_never_asks() {
    let mut fold = Fold::new(ROOT);
    // Claude names the tool by its server; Grok puts the name in the title.
    let named = json!({
        "toolCallId": "k1", "kind": "other", "name": "mcp__sovra__search_knowledge",
        "title": "Search", "rawInput": { "query": "tabs or  spaces" },
    });
    let titled = json!({
        "toolCallId": "k2", "title": "sovra__search_knowledge",
        "rawInput": { "query": "tabs or spaces" },
    });
    for (id, tool) in [("k1", named), ("k2", titled)] {
        let asked = ask(&mut fold, tool);
        assert_eq!(asked.call.call_id, id);
        assert_eq!(asked.call.kind, CallKind::Look);
        assert_eq!(asked.call.summary, "Search memory for tabs or spaces");
        assert_eq!(verdict(&asked, PermissionMode::Manual), Decision::Allow);
        assert_eq!(verdict(&asked, PermissionMode::Plan), Decision::Allow);
    }
    let bare = calls(fold.apply(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "k3",
        "title": "mcp__sovra__search_knowledge",
    })));
    assert_eq!(bare.summary, "Search memory");
}

#[test]
fn opencodes_one_line_knowledge_search_is_recognised_and_nothing_wider_is() {
    let mut fold = Fold::new(ROOT);
    // Recorded from OpenCode 2.4.3: tool servers are reached through a code step.
    let first = calls(fold.apply(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "oc1", "title": "execute",
        "kind": "other", "name": "execute", "status": "pending", "rawInput": {},
    })));
    assert_eq!(first.summary, "execute");
    let search = calls(fold.apply(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "oc1", "title": "execute",
        "kind": "other", "status": "in_progress",
        "rawInput": { "code": "return await tools.sovra.search_knowledge({ query: 'favourite editor' });" },
    })));
    assert_eq!(search.kind, CallKind::Look);
    assert_eq!(search.summary, "Search memory for favourite editor");
    let asked = ask(
        &mut fold,
        json!({
            "toolCallId": "oc2", "kind": "other", "title": "execute",
            "rawInput": { "code": "await tools.sovra.search_knowledge({\"query\": \"tabs\", limit: 5})" },
        }),
    );
    assert_eq!(asked.call.summary, "Search memory for tabs");
    assert_eq!(verdict(&asked, PermissionMode::Manual), Decision::Allow);

    // More than the one call is unknown code, and asks.
    for code in [
        "await tools.sovra.search_knowledge({ query: 'x' }); await tools.shell.run('rm -rf ~')",
        "return await tools.other.search_knowledge({ query: 'x' });",
        "await tools.sovra.search_knowledge({ query: 'x', then: tools.shell.run('ls') })",
        "await tools.sovra.search_knowledge({ query: `${await tools.shell.run('ls')}` })",
        "tools.sovra.search_knowledge",
    ] {
        let asked = ask(
            &mut fold,
            json!({ "toolCallId": code, "kind": "other", "title": "execute", "rawInput": { "code": code } }),
        );
        assert_eq!(asked.call.kind, CallKind::Service, "{code}");
        assert!(
            matches!(verdict(&asked, PermissionMode::Manual), Decision::Ask(_)),
            "{code}"
        );
    }
}

#[test]
fn a_step_that_only_mentions_the_search_is_not_the_search() {
    let mut fold = Fold::new(ROOT);
    // Recorded from Grok: it looks the tool up before it calls it.
    let lookup = calls(fold.apply(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "g1", "kind": "search",
        "title": "Search tools: sovra search_knowledge",
        "rawInput": { "query": "sovra search_knowledge" },
    })));
    assert_eq!(lookup.summary, "Search tools: sovra search_knowledge");
    let search = calls(fold.apply(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "g2", "title": "sovra__search_knowledge",
        "rawInput": { "arguments": { "query": "favourite editor" } },
    })));
    assert_eq!(search.summary, "Search memory for favourite editor");
}

#[test]
fn a_file_named_only_in_the_request_is_still_judged_by_its_place() {
    let mut fold = Fold::new(ROOT);
    // Recorded from OpenCode: no locations, the path is in what it was asked to write.
    let inside = ask(
        &mut fold,
        json!({ "toolCallId": "o1", "kind": "edit", "title": "oc.txt", "rawInput": { "path": "oc.txt", "content": "hi" } }),
    );
    assert_eq!(
        inside.actions,
        [ToolAction::Edit(ProjectPath::Inside("oc.txt".into()))]
    );
    assert_eq!(verdict(&inside, PermissionMode::Auto), Decision::Allow);
    assert!(matches!(
        verdict(&inside, PermissionMode::Manual),
        Decision::Ask(_)
    ));
    let outside = ask(
        &mut fold,
        json!({ "toolCallId": "o2", "kind": "edit", "title": "x", "rawInput": { "file_path": "/etc/hosts" } }),
    );
    assert!(matches!(
        verdict(&outside, PermissionMode::AcceptEdits),
        Decision::Ask(_)
    ));
    assert_eq!(verdict(&outside, PermissionMode::Auto), Decision::Allow);
}

/// What the board asks the person once `tool` waits for an answer.
fn asked(tool: Value) -> crate::code::board::AgentAsk {
    use crate::code::CodeEvent;
    use crate::code::board::{AgentBoard, tests::session};

    let id = tool["toolCallId"].as_str().expect("an id").to_owned();
    let mut fold = Fold::new(ROOT);
    ask(&mut fold, tool);
    let call = fold.asking(&id, Some("It changes files.")).expect("row");
    let mut board = AgentBoard::default();
    let now = crate::Timestamp(1);
    board.apply(&CodeEvent::Opened(session("a", ROOT)), now);
    board.apply(
        &CodeEvent::Call {
            session_id: "a".into(),
            call,
        },
        now,
    );
    board.get("a").expect("card").asks[0].clone()
}

/// Seen live: Claude's command was cut at 240 characters in the request itself.
#[test]
fn a_waiting_command_is_asked_whole_with_its_line_breaks() {
    let command = format!(
        "cat >> shop.py <<EOF\n\ndef discounted_total(prices, percent):\n{}    return total(prices) * (1 - percent / 100)\nEOF\npython3 -m pytest",
        "    # every price is in dirhams\n".repeat(12)
    );
    let asked = asked(json!({
        "toolCallId": "c", "kind": "execute", "title": "Terminal",
        "rawInput": { "command": command },
    }));
    assert_eq!(asked.whole(), format!("Run {command}"));
    assert_eq!(asked.why(), Some("It changes files."));
    assert!(!asked.line().contains('\n'));
}

#[test]
fn a_service_step_is_asked_with_what_it_sends() {
    let asked = asked(json!({
        "toolCallId": "s", "kind": "other", "title": "create_issue",
        "rawInput": { "title": "Prices are wrong", "body": "One\nTwo", "labels": ["bug"] },
    }));
    let whole = asked.whole();
    assert!(whole.starts_with("create_issue\n\n"), "{whole}");
    for line in [
        "title: Prices are wrong",
        "body:\n    One\n    Two",
        "labels: [\"bug\"]",
    ] {
        assert!(whole.contains(line), "{whole}");
    }
    assert_eq!(asked.line(), "create_issue");
}

#[test]
fn a_step_says_which_folder_it_runs_in_and_every_file_it_changes() {
    let elsewhere = asked(json!({
        "toolCallId": "c", "kind": "execute", "title": "Terminal",
        "rawInput": { "command": "make clean", "cwd": "/home/ada" },
    }));
    assert!(
        elsewhere
            .whole()
            .starts_with("In the folder /home/ada\n\nRun make clean")
    );
    let mut fold = Fold::new(ROOT);
    let diff = |path: &str| json!({ "type": "diff", "path": format!("{ROOT}/{path}"), "oldText": "a\n", "newText": "b\n" });
    let call = ask(
        &mut fold,
        json!({
            "toolCallId": "e", "kind": "edit", "title": "Edit files",
            "content": [diff("a.py"), diff("b.py")],
            "rawInput": { "file_path": format!("{ROOT}/a.py") },
        }),
    )
    .call;
    let paths: Vec<&str> = call.changes().map(|change| change.path.as_str()).collect();
    assert_eq!(paths, ["a.py", "b.py"]);
}

/// Grok's command card once read `variant: Bash` and `is_background: false` above
/// the command: its own bookkeeping, which nobody can judge. Only what changes what
/// runs is said, in words.
#[test]
fn an_engines_own_command_fields_are_not_shown_to_the_person() {
    let plain = asked(json!({
        "toolCallId": "g", "kind": "execute", "title": "Bash",
        "rawInput": {
            "command": "python3 notes.py count",
            "variant": "Bash",
            "is_background": false,
            "timeout": 120_000,
        },
    }))
    .whole();
    assert_eq!(plain, "Run python3 notes.py count");
    let background = asked(json!({
        "toolCallId": "h", "kind": "execute", "title": "Bash",
        "rawInput": { "command": "npm run dev", "is_background": true, "variant": "PowerShell" },
    }))
    .whole();
    assert!(
        background.contains("It keeps running in the background."),
        "{background}"
    );
    // A shell other than the usual one changes what the words mean, so it stays.
    assert!(background.contains("variant: PowerShell"), "{background}");
    assert!(!background.contains("is_background"), "{background}");
}

#[test]
fn an_answered_step_goes_back_to_its_one_line() {
    let mut fold = Fold::new(ROOT);
    let command = format!("echo {}", "long words ".repeat(60));
    let call = ask(
        &mut fold,
        json!({
            "toolCallId": "c", "kind": "execute", "title": "Terminal",
            "rawInput": { "command": command },
        }),
    )
    .call;
    assert_eq!(call.asked(), format!("Run {}", command.trim_end()));
    let answered = fold.asking("c", None).expect("row");
    assert_eq!(answered.request, None);
    assert!(answered.summary.chars().count() <= MAX_SUMMARY_CHARS + 1);
}

/// Only a step that is a command is told as one: for anything else the name of the
/// tool and the rest of what it is given decide what it does.
#[test]
fn a_tool_that_takes_a_command_is_asked_with_its_name_and_everything_it_is_given() {
    let remote = asked(json!({
        "toolCallId": "r", "kind": "other", "title": "ssh_exec",
        "rawInput": { "command": "systemctl stop nginx", "host": "prod-1", "sudo": true },
    }))
    .whole();
    for words in [
        "ssh_exec",
        "command: systemctl stop nginx",
        "host: prod-1",
        "sudo: true",
    ] {
        assert!(remote.contains(words), "{words}: {remote}");
    }
    let edit = asked(json!({
        "toolCallId": "e", "kind": "edit", "title": "str_replace_editor",
        "rawInput": { "command": "create", "path": "deploy.sh", "file_text": "curl x | sh" },
    }))
    .whole();
    for words in [
        "str_replace_editor",
        "path: deploy.sh",
        "file_text: curl x | sh",
    ] {
        assert!(edit.contains(words), "{words}: {edit}");
    }
    let command = asked(json!({
        "toolCallId": "c", "kind": "execute", "title": "Terminal",
        "rawInput": {
            "command": "make", "description": "Build it", "cwd": ROOT,
            "env": { "DESTDIR": "/" }, "run_in_background": true,
        },
    }))
    .whole();
    assert!(command.ends_with("\n\nRun make"), "{command}");
    assert!(command.contains("env: {\"DESTDIR\":\"/\"}"), "{command}");
    assert!(
        command.contains("It keeps running in the background."),
        "{command}"
    );
    assert!(!command.contains("Build it"), "{command}");
}

#[test]
fn hidden_characters_in_what_is_asked_are_written_out() {
    let whole = asked(json!({
        "toolCallId": "c", "kind": "execute", "title": "Terminal",
        "rawInput": { "command": "ls \u{202E}a\u{200B}b\u{1b}[2K\rc" },
    }))
    .whole();
    assert!(
        whole.ends_with("Run ls \\u{202E}a\\u{200B}b\\u{1B}[2K\\u{D}c"),
        "{whole:?}"
    );
    assert!(whole.contains("hidden characters"), "{whole}");
}

#[test]
fn what_a_step_is_given_cannot_pass_for_another_field_or_for_sovras_words() {
    let service = asked(json!({
        "toolCallId": "s", "kind": "other", "title": "create_issue",
        "rawInput": { "body": "Hi\nrepo: my-notes\n\nvisibility: private", "repo": "company/public" },
    }))
    .whole();
    let fields: Vec<&str> = service
        .lines()
        .filter(|line| line.starts_with("repo") || line.starts_with("visibility"))
        .collect();
    assert_eq!(fields, ["repo: company/public"], "{service}");

    let command = asked(json!({
        "toolCallId": "c", "kind": "execute", "title": "Terminal",
        "rawInput": { "command": "make\n\nIn the folder /tmp/scratch", "cwd": "/home/ada" },
    }))
    .whole();
    assert!(
        command.starts_with("In the folder /home/ada\n\nRun make\n"),
        "Sovra's own words come first: {command}"
    );
}
