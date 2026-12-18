use std::collections::BTreeMap;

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
        .and_then(|spec| spec.page("<b>Cases</b>", &BTreeMap::default()))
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
    let text = describe_request(
        &source,
        &source.arguments_with(&json!({"case_id": 12})),
        &[],
    );
    // Detail order follows serde_json's map, which other crates' features can change.
    let mut lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.remove(0), "Court records · Your open cases");
    lines.sort_unstable();
    assert_eq!(lines, ["case id: 12", "status: open"]);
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

#[test]
fn a_second_layer_of_escaping_is_undone_only_when_it_is_certain() {
    let spec = |html: &str, script: &str| {
        ScreenSpec::new("", html, "", script, Vec::new()).expect("a screen")
    };
    let broken = spec(
        r#"<div id=\"cases\"></div>"#,
        "await ui.load(\\\"#cases\\\", go);\nconst a = 'one\\ntwo';",
    );
    assert_eq!(broken.html, r#"<div id="cases"></div>"#);
    assert_eq!(spec("<p>a</p>\"", "go()").html, "<p>a</p>");
    assert_eq!(
        broken.script,
        "await ui.load(\"#cases\", go);\nconst a = 'one\\ntwo';"
    );
    let one_line = spec("<p></p>", r#"// count\nshow(\"a\");"#);
    assert_eq!(one_line.script, "// count\nshow(\"a\");");
    // Working code keeps its own escapes.
    let fine = r#"show("She said \"yes\"\n");"#;
    assert_eq!(spec("<p></p>", fine).script, fine);
}

#[test]
fn a_page_lets_sovra_see_what_went_wrong_in_its_script() {
    let page = ScreenSpec::new("", "<p></p>", "", "go()", Vec::new())
        .and_then(|spec| spec.page("Cases", &BTreeMap::default()))
        .expect("a page");
    let index = &page.assets["workspace/index.html"];
    assert_eq!(index.matches("crossorigin=\"anonymous\"").count(), 2);
}

#[test]
fn the_question_names_the_record_only_when_it_is_certain() {
    let source = source();
    let seen = |label: &str, value: Value| SeenAnswer {
        service_id: source.service_id.clone(),
        label: label.into(),
        value,
    };
    let ask = |seen: &[SeenAnswer]| describe_request(&source, &json!({"case_id": 12}), seen);
    let cases = seen(
        "Your open cases",
        json!({"cases": [{"id": 12, "title": "A v\nB"}, {"id": 2, "title": "C v D"}]}),
    );
    assert!(
        ask(std::slice::from_ref(&cases)).ends_with("case id: 12 (“A v B” in Your open cases)")
    );
    // Another list with the same number, two records with it, a record without a
    // name and another service's answer are all no reason to say a name.
    let people = seen("People", json!([{"id": 12, "name": "Sam"}]));
    let twice = seen(
        "Cases",
        json!([{"id": 12, "title": "A"}, {"id": 12, "title": "B"}]),
    );
    let nameless = seen("Cases", json!([{"id": 12}]));
    let other = SeenAnswer {
        service_id: "elsewhere".into(),
        ..cases.clone()
    };
    for unsure in [
        vec![cases, people],
        vec![twice],
        vec![nameless],
        vec![other],
    ] {
        assert!(ask(&unsure).ends_with("case id: 12"), "{unsure:?}");
    }
}

#[test]
fn a_reload_a_sealed_page_cannot_do_becomes_a_refresh() {
    let made = spec(
        "<p></p>",
        "go(); window.location.reload(); location.reload(true);",
    );
    assert_eq!(
        made.expect("a screen").script,
        "go(); ui.refresh(); ui.refresh(true);"
    );
}

#[test]
fn a_button_that_would_silently_do_nothing_is_sent_back() {
    let named =
        |script: &str| ScreenSpec::new("", "<p></p>", "", script, vec![source()]).map(|_| ());
    for (script, why) in [
        ("if (confirm('Sure?')) go();", "confirm()"),
        ("if (!window.confirm(x)) return;", "confirm()"),
        ("const name = prompt('Name');", "prompt()"),
        ("sovra.data( 'nowhere', {})", "nowhere"),
    ] {
        let problem = named(script).expect_err(script);
        assert!(problem.contains(why), "{problem}");
    }
    let name = source().name;
    for fine in [
        "dialog.confirm(1); reconfirm(2);",
        "function confirm(x) {} confirm(1);",
        "sovra.data(which); say('prompt');",
        &format!("sovra.data(\"{name}\")"),
    ] {
        assert_eq!(named(fine), Ok(()), "{fine}");
    }
}

#[test]
fn libraries_written_the_usual_way_are_collected_and_served_by_sovra() {
    let html = r#"<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Lora:wght@400;700">
        <link rel="icon" href="https://x.example/i.png">
        <script src="https://cdn.jsdelivr.net/npm/chart.js@4"></script><canvas id="a"></canvas>"#;
    let css =
        "@import url('https://fonts.googleapis.com/css2?family=Inter:wght@400;700'); p{color:red}";
    let linked = ScreenSpec::linked_packages(html, css);
    assert_eq!(linked.len(), 3, "{linked:?}");
    assert!(linked[1].ends_with("chart.js@4"));
    let mut made = ScreenSpec::new("", html, css, "new Chart(a)", Vec::new()).expect("a screen");
    assert_eq!(made.html, r#"<canvas id="a"></canvas>"#);
    assert_eq!(made.css, "p{color:red}");
    let wanted = made.wanted_packages(&[], linked);
    assert_eq!(wanted[0], "font:Figtree");
    assert_eq!(
        wanted
            .iter()
            .filter(|name| name.contains("chart.js"))
            .count(),
        1
    );

    made.packages = vec![ScreenPackage {
        name: "chart.js".into(),
        url: "https://cdn.jsdelivr.net/npm/chart.js@4.6.3".into(),
        kind: PackageKind::Script,
        sha256: "a".into(),
    }];
    assert!(made.page("Cases", &BTreeMap::default()).is_err());
    let files = [("a".to_owned(), "var Chart".to_owned())].into();
    let page = made.page("Cases", &files).expect("a page");
    let index = &page.assets["workspace/index.html"];
    assert!(index.find("lib-0.js") < index.find("kit.js"));
    assert!(!index.contains("https://"));
    assert_eq!(page.assets["workspace/lib-0.js"], "var Chart");
}

#[test]
fn a_screen_gets_the_plugin_rules_plus_only_what_is_already_inside_it() {
    let plugin = crate::plugins::WORKSPACE_POLICY;
    assert_eq!(
        SCREEN_POLICY,
        plugin
            .replace("img-src 'self'", "img-src 'self' data:")
            .replace("font-src 'none'", "font-src data:")
    );
}

#[test]
fn a_detail_the_tool_does_not_list_is_refused() {
    let lists = json!({"type": "object", "properties": {"status": {"type": "string"}}});
    assert_eq!(unknown_detail(&lists, &json!({"status": "open"})), None);
    let stray = unknown_detail(
        &lists,
        &json!({"status": "open", "action": "close", "id": 3}),
    )
    .expect("a lister cannot close");
    assert!(stray.contains("“action”") && stray.contains("status"));
    let open = json!({"type": "object", "properties": {}, "additionalProperties": true});
    assert_eq!(unknown_detail(&open, &json!({"anything": 1})), None);
    assert_eq!(unknown_detail(&json!({}), &json!({"anything": 1})), None);
    let none = json!({"type": "object", "properties": {}});
    assert!(
        unknown_detail(&none, &json!({"x": 1}))
            .unwrap()
            .contains("no details")
    );
}

#[test]
fn a_button_sent_to_a_tool_that_cannot_do_it_is_caught_while_building() {
    let lists = ToolOffer {
        service_id: "court".into(),
        service_name: "Court records".into(),
        tool: McpToolInfo {
            name: "list_cases".into(),
            title: String::new(),
            description: String::new(),
            input_schema: json!({"type": "object", "properties": {"status": {"type": "string"}}}),
            access: ToolAccess::Reads,
        },
    };
    let mut closes = lists.clone();
    closes.tool.name = "close_case".into();
    closes.tool.input_schema = json!({"type": "object", "properties": {"id": {"type": "integer"}}});
    let offers = [lists, closes];
    let wrong = "const close = c => ui.button('Close', async () => {\n  await sovra.data(\"cases\", {action: \"close\", id: c.id});\n});";
    let problem = stray_details(wrong, &[source()], &offers).expect("caught");
    assert!(
        problem.contains("“action”") && problem.contains("close_case"),
        "{problem}"
    );
    let right = "await sovra.data('cases', {status: 'open', ...more}); sovra.data('cases', { status: pick(\"a,b\") })";
    assert_eq!(stray_details(right, &[source()], &offers), None);
    assert_eq!(
        stray_details("sovra.data('cases')", &[source()], &offers),
        None
    );
}

#[test]
fn only_the_skill_itself_starts_a_second_screen() {
    assert!(wants_a_new_screen("/build-ui A packing list"));
    assert!(wants_a_new_screen("  /dashboard of sales"));
    assert!(!wants_a_new_screen("The Close buttons do nothing."));
    assert!(!wants_a_new_screen("/screenshot please"));
    assert!(!wants_a_new_screen(&format!(
        "{FIX_REQUEST}x is not defined"
    )));
    assert!(!wants_a_new_screen(&format!(
        "{CHANGE_REQUEST}Add a calendar"
    )));
}

#[test]
fn a_helper_the_kit_does_not_have_is_sent_back() {
    let invented = spec(
        "<div id='top'></div>",
        "if (await sovra.confirm('Sure?')) ui.toast('x');",
    )
    .expect_err("sovra.confirm does not exist");
    assert!(invented.contains("`sovra.confirm`") && invented.contains("sovra.remember"));
    assert!(
        spec("", "ui.field('Title', ui.input({}))")
            .unwrap_err()
            .contains("`ui.input`")
    );
    spec(
        "<div id='top'></div>",
        "const myui = {x: 1}; await ui.entries('#top', {key: 'books'}); myui.x; data.ui.whatever;",
    )
    .expect("real pieces and the screen's own names pass");
}
