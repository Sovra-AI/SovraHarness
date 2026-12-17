use serde_json::json;

use super::*;
use crate::mcp::{McpToolInfo, ToolOffer};

fn source() -> ScreenSource {
    ScreenSource {
        name: "cases".into(),
        label: "Your open cases".into(),
        service_id: "court".into(),
        service_name: "Court records".into(),
        tool: "list_cases".into(),
        arguments: json!({"status": "open"}),
    }
}

fn spec(html: &str, script: &str) -> Result<ScreenSpec, String> {
    ScreenSpec::new("My cases", html, "", script, vec![source()])
}

fn offer(service: &str, tool: &str) -> ToolOffer {
    ToolOffer {
        service_id: service.into(),
        service_name: service.to_uppercase(),
        tool: McpToolInfo {
            name: tool.into(),
            title: String::new(),
            description: String::new(),
            input_schema: json!({}),
            access: ToolAccess::Reads,
        },
    }
}

#[test]
fn a_whole_document_is_split_into_the_parts_that_may_run() {
    let made = spec(
        "<!doctype html><html><head><style>h1{color:red}</style></head><body class=\"x\"><h1>Hi</h1><script>go()</script></body></html>",
        "later()",
    )
    .expect("valid");
    assert_eq!(made.html, "<h1>Hi</h1>");
    assert_eq!(made.css, "h1{color:red}");
    assert_eq!(made.script, "go()\nlater()");
    assert_eq!(ScreenSpec::parse(&made.to_content()), Ok(made));
}

#[test]
fn splitting_survives_unfinished_and_unusual_markup() {
    for html in [
        "<style",
        "<script>x",
        "<body",
        "é<script>é</script>é",
        "<styled-a>b</styled-a>",
        "</body><body>",
    ] {
        let _ = edit::split_document(html);
    }
    assert_eq!(
        edit::split_document("<styled-a>b</styled-a>").0,
        "<styled-a>b</styled-a>"
    );
}

#[test]
fn a_handler_in_the_markup_is_explained_and_ordinary_words_are_not() {
    assert!(spec("<button onclick=\"x()\">Go</button>", "").is_err_and(|e| e.contains("onclick")));
    assert!(spec("<p title=\"a onclick=b\">once = on = one</p>", "").is_ok());
}

#[test]
fn empty_oversized_and_misnamed_screens_are_refused() {
    assert!(spec(" ", "").is_err());
    assert!(spec("<p>x</p>", &"x".repeat(MAX_SCREEN_PART_BYTES + 1)).is_err());
    let mut bad = source();
    bad.name = "My Cases".into();
    assert!(ScreenSpec::new("", "<p>x</p>", "", "", vec![bad]).is_err());
    assert!(ScreenSpec::new("", "<p>x</p>", "", "", vec![source(), source()]).is_err());
}

#[test]
fn the_page_passes_the_same_checks_as_an_installed_plugin_page() {
    let page = spec("<h1>Hi</h1>", "await sovra.data('cases')")
        .and_then(|spec| spec.page("<b>Cases</b>"))
        .expect("page");
    page.validate().expect("checked package");
    let index = &page.assets["workspace/index.html"];
    assert!(index.contains("&lt;b&gt;Cases&lt;/b&gt;") && !index.contains("<title><b>"));
}

#[test]
fn looking_is_free_once_allowed_and_changing_always_asks() {
    let source = source();
    let allowed = [source.digest()];
    let same = json!({});
    let more = json!({"status": "closed"});
    let decide = |access, asked, allowed: &[String]| permission(&source, access, asked, allowed);
    assert_eq!(decide(ToolAccess::Reads, &same, &[]), Permission::Refuse);
    assert_eq!(decide(ToolAccess::Unknown, &same, &[]), Permission::Refuse);
    assert_eq!(decide(ToolAccess::Reads, &more, &allowed), Permission::Run);
    assert_eq!(
        decide(ToolAccess::Unknown, &same, &allowed),
        Permission::Run
    );
    assert_eq!(
        decide(ToolAccess::Unknown, &more, &allowed),
        Permission::Ask
    );
    assert_eq!(
        decide(ToolAccess::Changes, &same, &allowed),
        Permission::Ask
    );
}

#[test]
fn approval_follows_what_is_sent_not_what_it_is_called() {
    let first = source();
    let mut renamed = source();
    renamed.label = "Cases".into();
    assert_eq!(first.digest(), renamed.digest());
    let mut wider = source();
    wider.arguments = json!({});
    assert_ne!(first.digest(), wider.digest());
    let screen = spec("<p>x</p>", "").expect("valid");
    assert_eq!(screen.waiting(|_| ToolAccess::Reads, &[]).len(), 1);
    assert_eq!(
        screen.waiting(|_| ToolAccess::Reads, &[first.digest()]),
        [] as [&ScreenSource; 0]
    );
}

#[test]
fn the_question_shows_every_detail() {
    let source = source();
    let text = describe_request(&source, &source.arguments_with(&json!({"case_id": 12})));
    assert_eq!(
        text,
        "Court records · Your open cases\ncase id: 12\nstatus: open"
    );
}

#[test]
fn edits_apply_together_or_not_at_all() {
    let screen = spec("<p>a</p><p>a</p>", "one()").expect("valid");
    let edit = |part, find: &str, replace: &str| ScreenEdit {
        part,
        find: find.into(),
        replace: replace.into(),
    };
    let next = screen
        .edited(&[
            edit(ScreenPart::Script, "one()", "two()"),
            edit(ScreenPart::Css, "", "p{}"),
        ])
        .expect("edited");
    assert_eq!(
        (next.script.as_str(), next.css.as_str()),
        ("two()", "\np{}")
    );
    assert!(
        screen
            .edited(&[edit(ScreenPart::Html, "<p>a</p>", "")])
            .is_err_and(|e| e.contains("2 times"))
    );
    assert!(
        screen
            .edited(&[edit(ScreenPart::Script, "gone", "")])
            .is_err()
    );
}

#[test]
fn sources_bind_only_to_tools_the_person_connected() {
    let draft = |tool: &str| {
        vec![SourceDraft {
            name: "cases".into(),
            tool: tool.into(),
            label: String::new(),
            arguments: json!({}),
        }]
    };
    let offers = [
        offer("court", "list_cases"),
        offer("work", "list_tasks"),
        offer("home", "list_tasks"),
    ];
    let bound = bind_sources(draft("list_cases"), &offers).expect("bound");
    assert_eq!(
        (bound[0].service_id.as_str(), bound[0].label.as_str()),
        ("court", "list cases")
    );
    let full = crate::mcp::tool_alias("home", "list_tasks");
    assert_eq!(
        bind_sources(draft(&full), &offers).expect("bound")[0].service_id,
        "home"
    );
    assert!(bind_sources(draft("list_tasks"), &offers).is_err());
    assert!(bind_sources(draft("delete_all"), &offers).is_err());
}

#[test]
fn page_messages_are_bounded_and_links_are_what_they_look_like() {
    let parse = |action: Value| {
        ScreenRequest::parse(&json!({"version": 1, "request_id": 1, "action": action}).to_string())
    };
    assert!(parse(json!({"type": "data", "name": "cases", "arguments": null})).is_ok());
    assert!(parse(json!({"type": "data", "name": "cases", "arguments": {}, "tool": "x"})).is_err());
    assert!(parse(json!({"type": "recall"})).is_ok());
    assert!(parse(json!({"type": "open_link", "url": "https://example.org/a?b=c"})).is_ok());
    for url in [
        "http://example.org",
        "https://",
        "https://bank.com@evil.org",
        "https://a.org/\u{202e}b",
        "file:///etc",
    ] {
        assert!(
            parse(json!({"type": "open_link", "url": url})).is_err(),
            "{url}"
        );
    }
    let asked = parse(json!({"type": "ask", "text": "a\n\n b\u{7}"})).expect("valid");
    assert_eq!(asked.action, ScreenAction::Ask { text: "a b".into() });
}

#[test]
fn what_a_screen_remembers_has_a_valid_private_place() {
    crate::plugins::workspace_data_file(&screen_data_id("artifact-12ab"), 1).expect("valid name");
}
