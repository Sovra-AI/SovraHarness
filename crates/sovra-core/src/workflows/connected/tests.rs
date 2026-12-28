use super::super::summary::{action_outline, call_words};
use super::*;
use crate::mcp::parse_tool_list;
use crate::time_zone::LocalZone;
use crate::workflows::{
    ActionCall, AskKind, AskStep, Definition, DoStep, FindingKind, FlowShape, GateAnswer, Input,
    Number, OnExpiry, Reference, RunId, Step, StepApp, StepId, Template, Who, WorkflowId,
    builtin_actions, can_do_card, check, decide, layout_as, sentences,
};

/// A service that behaves as Notion's does, and one that nobody checked.
pub(crate) fn services() -> Vec<McpService> {
    let tools = json!({ "tools": [
        { "name": "notion-search", "title": "Search", "description": "Search the workspace",
          "inputSchema": { "type": "object", "required": ["query"], "properties": {
              "query": { "type": "string", "description": "What to look for" },
              "query_type": { "type": "string", "enum": ["internal", "user"] },
              "page_size": { "type": "integer" },
              "page_token": { "type": "string" },
              "filters": { "type": "object", "properties": {
                  "created_by": { "type": "array", "items": { "type": "string" } },
                  "free": { "type": "object", "additionalProperties": true } } } } },
          "annotations": { "readOnlyHint": true } },
        { "name": "notion-fetch", "description": "Read one page",
          "inputSchema": { "type": "object", "required": ["id"],
              "properties": { "id": { "anyOf": [{ "type": "string" }, { "type": "null" }] } } },
          "annotations": { "readOnlyHint": true } },
        { "name": "notion-create-pages", "description": "Make pages",
          "inputSchema": { "type": "object", "required": ["pages"],
              "properties": { "pages": { "type": "array", "items": { "$ref": "#/$defs/page" } } },
              "$defs": { "page": { "type": "object", "required": ["content"], "properties": {
                  "content": { "type": "string" }, "properties": { "type": "object" } } } } },
          "annotations": { "readOnlyHint": false } },
    ] });
    let mut notion = McpService {
        id: "svc-n".into(),
        name: "Notion".into(),
        address: "https://mcp.notion.com/mcp".into(),
        tools: parse_tool_list(&tools),
        ..McpService::default()
    };
    notion.let_workflows(true, true);
    let mut other = McpService {
        id: "svc-o".into(),
        name: "Letters".into(),
        address: "https://letters.example.org/mcp".into(),
        tools: parse_tool_list(&json!({ "tools": [
            { "name": "find", "inputSchema": { "type": "object",
                "properties": { "text": { "type": "string" } } },
              "annotations": { "readOnlyHint": true } } ] })),
        ..McpService::default()
    };
    other.let_workflows(true, false);
    vec![notion, other]
}

fn catalogue() -> ActionCatalogue {
    with_connected(builtin_actions(), &services())
}

fn act(id: &str, action: ActionName, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: id.into(),
        action,
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, give)| ((*name).to_owned(), give.clone()))
            .collect(),
    })
}

fn fixed(text: &str) -> Input {
    Input::Value(Value::text(text))
}

fn answer_of(step: &str) -> Input {
    Input::From(Reference::new(step, [ANSWER]))
}

fn search(id: &str, query: Input) -> Step {
    act(
        id,
        connected_name("svc-n", "notion-search"),
        &[("query", query)],
    )
}

fn ask(id: &str, on_expiry: OnExpiry) -> Step {
    Step::AskMeFirst(AskStep {
        id: id.into(),
        question: Template::plain("Go on?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 3_600_000,
        on_expiry,
    })
}

fn workflow(steps: &[Step]) -> Definition {
    let mut made = Definition::draft(WorkflowId::from("w"), "Tasks");
    made.steps = steps.to_vec();
    made
}

fn kinds(steps: &[Step]) -> Vec<FindingKind> {
    check(&workflow(steps), &catalogue())
        .errors()
        .map(|finding| finding.kind)
        .collect()
}

#[test]
fn a_tool_reads_as_a_sentence_and_the_card_says_where_it_sends() {
    let steps = [
        search("find", fixed("tasks due this week")),
        act(
            "there",
            connected_name("svc-o", "find"),
            &[("text", fixed("rent"))],
        ),
    ];
    let made = workflow(&steps);
    let lines: Vec<String> = sentences(&made, &catalogue(), &LocalZone::utc())
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        lines[1],
        "1. Do: use \"Search\" in Notion, looking for \"tasks due this week\"."
    );
    assert_eq!(
        lines[2],
        "2. Do: use \"Find\" in Letters, with the text \"rent\"."
    );
    let card = can_do_card(&made, &catalogue(), &LocalZone::utc());
    assert_eq!(
        card.looks_up,
        ["Notion", "Letters, at letters.example.org"],
        "a name somebody typed is not where it goes"
    );
    for nothing in [card.reads, card.changes, card.sends] {
        assert_eq!(nothing, Vec::<String>::new());
    }
    let there = catalogue();
    let words = |name: &ActionName| connected_words(there.get(name).unwrap());
    let found = connected_name("svc-n", "notion-search");
    assert_eq!(words(&found), Some(("Notion", "Search")));
    assert_eq!(words(&"files.list".into()), None);
}

/// The names services really give their tools, and what a person reads.
#[test]
fn a_name_made_for_a_program_reads_as_words() {
    let called = |app: &str, address: &str, name: &str, title: &str| {
        let service = McpService {
            id: "svc".into(),
            name: app.into(),
            address: address.into(),
            ..McpService::default()
        };
        let tools = json!({ "tools": [ { "name": name, "title": title, "inputSchema": {} } ] });
        title_of(&service, &parse_tool_list(&tools)[0])
    };
    let notion = "https://mcp.notion.com/mcp";
    for (name, title, reads) in [
        ("notion-search", "", "Search"),
        ("notion-create-pages", "notion-create-pages", "Create pages"),
        ("API-post-search", "", "Search"),
        ("API-retrieve-a-page", "", "Retrieve a page"),
        ("API-post-page", "", "Create page"),
        ("API-patch-page", "", "Change page"),
        ("API-get-user", "", "Get user"),
        ("getUserById", "", "Get user by ID"),
        ("fetch_url", "", "Fetch web address"),
        (
            "search",
            "Look through your pages",
            "Look through your pages",
        ),
        ("...", "", "Do something"),
    ] {
        assert_eq!(called("Notion", notion, name, title), reads, "{name}");
        assert_eq!(called("Work notes", notion, name, title), reads, "{name}");
    }
}

/// What a sentence says of each kind of thing an app can be given.
#[test]
fn every_kind_of_input_reads_in_a_sentence() {
    let mut service = services().remove(1);
    // By the alphabet, as every build reads them: only one with the whole of Sovra in it
    // keeps the service's own order.
    let tool = |looks: bool| {
        parse_tool_list(&json!({ "tools": [ { "name": "list_things",
            "inputSchema": { "type": "object", "required": ["query"], "properties": {
                "archived": { "type": "boolean" },
                "from": { "type": "object", "properties": { "date": { "type": "string" } } },
                "limit": { "type": "integer" },
                "page_id": { "type": "string" },
                "query": { "type": "string" },
                "sort_by": { "type": "string" },
                "until": { "type": "object", "properties": { "date": { "type": "string" } } } } },
            "annotations": { "readOnlyHint": looks } } ] }))
        .remove(0)
    };
    let given = |spec: &ActionSpec| {
        let inputs = spec
            .inputs
            .keys()
            .map(|name| {
                let value = match name.as_str() {
                    "limit" => Value::number(5),
                    "archived" => Value::YesNo(false),
                    name => Value::text(name),
                };
                (name.clone(), value)
            })
            .collect();
        call_words(&spec.sentence, &inputs, &spec.inputs, &BTreeMap::new())
    };
    let spec = connected_action(&service, &tool(true)).unwrap();
    assert_eq!(
        given(&spec),
        "use \"List things\" in Letters, looking for \"query\", archived: no, with the from \
         date \"from.date\", at most 5, with the page ID \"page_id\", sort by \"sort_by\", \
         with the until date \"until.date\""
    );
    // Something that changes things is never said to look for anything.
    service.let_workflows(true, true);
    let spec = connected_action(&service, &tool(false)).unwrap();
    assert_eq!(spec.inputs["query"].label, "Query");
    assert!(given(&spec).starts_with("use \"List things\" in Letters, with the query \"query\""));
    assert_eq!(connected_app(&spec.name, &spec.sentence), Some("Letters"));
    assert_eq!(connected_app(&"files.list".into(), &spec.sentence), None);
}

/// In both ways the picture is drawn, a step says which app it is in.
#[test]
fn the_picture_says_which_app_a_step_is_in() {
    let made = workflow(&[
        search("find", fixed("tasks")),
        act("say", "chat.say".into(), &[("text", fixed("Hi"))]),
    ]);
    let apps = |all: &ActionCatalogue, shape: FlowShape| -> Vec<Option<StepApp>> {
        layout_as(&made, all, &LocalZone::utc(), shape)
            .boxes
            .into_iter()
            .map(|one| one.app)
            .collect()
    };
    for shape in [FlowShape::SideBySide, FlowShape::OneColumn { width: 12 }] {
        let notion = StepApp::Named("Notion".into());
        assert_eq!(apps(&catalogue(), shape), [None, Some(notion), None]);
        let gone = Some(StepApp::NotHere);
        assert_eq!(apps(&builtin_actions(), shape), [None, gone, None]);
    }
}

/// A step whose app is not here any more reads as a sentence too.
#[test]
fn a_step_of_an_app_that_is_gone_still_reads() {
    let made = workflow(&[search("find", fixed("tasks"))]);
    let lines = sentences(&made, &builtin_actions(), &LocalZone::utc());
    assert_eq!(
        lines[1].to_string(),
        "1. Do: use \"Notion search\" in an app that is not connected here."
    );
    let card = can_do_card(&made, &builtin_actions(), &LocalZone::utc()).text();
    assert!(
        card.contains("Whatever \"Notion search\" changes."),
        "{card}"
    );
    assert!(!card.contains("svc-n"), "{card}");
}

/// Looking something up is not sending, and the words looked for leave this computer all
/// the same.
#[test]
fn looking_something_up_in_an_app_is_said_as_that() {
    let hello = act(
        "hello",
        "chat.say".into(),
        &[("text", fixed("Good morning"))],
    );
    let told = |steps: &[Step]| can_do_card(&workflow(steps), &catalogue(), &LocalZone::utc());
    let card = told(&[
        hello,
        ask("okay", OnExpiry::Refuse),
        search("find", fixed("tasks")),
    ]);
    assert_eq!(
        card.text(),
        "\
What this can do

It looks things up in:
- Notion. The words it looks for go there

It can change:
- Nothing

It will ask:
- \"Go on?\" waits up to 1 hour

It writes to you in the chat.
"
    );
    // A screen that has only the four lists does not write "Nowhere".
    assert_eq!(
        card.everywhere_it_sends(),
        ["Notion. The words it looks for go there"]
    );
    // What Notion answered goes back to Notion, and that is nothing new. To another app it
    // is.
    let fetch = act(
        "open",
        connected_name("svc-n", "notion-fetch"),
        &[("id", answer_of("find"))],
    );
    let there = act(
        "there",
        connected_name("svc-o", "find"),
        &[("text", answer_of("find"))],
    );
    let card = told(&[search("find", fixed("tasks")), fetch, there]);
    assert_eq!(
        card.sends,
        ["Letters, at letters.example.org. What goes there: the app's answer"]
    );
    assert!(
        card.text().contains(
            "- Notion\n- Letters, at letters.example.org\n- The words it looks for go to each \
             of them\n"
        ),
        "{}",
        card.text()
    );
}

#[test]
fn what_an_app_answered_is_not_called_a_persons_answer() {
    let made = workflow(&[
        search("find", fixed("tasks")),
        act(
            "open",
            connected_name("svc-n", "notion-fetch"),
            &[("id", answer_of("find"))],
        ),
    ]);
    let lines = sentences(&made, &catalogue(), &LocalZone::utc());
    assert_eq!(
        lines[2].to_string(),
        "2. Do: use \"Fetch\" in Notion, with the ID [the app's answer from step 1]."
    );
}

#[test]
fn what_a_tool_takes_is_one_flat_list_and_goes_back_as_it_was() {
    let services = services();
    let search = &services[0].tools[0];
    let spec = connected_action(&services[0], search).unwrap();
    let names: Vec<&str> = spec.inputs.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "filters.created_by",
            "filters.free",
            "page_size",
            "query",
            "query_type"
        ],
        "and what is called a token is never asked for"
    );
    assert!(spec.inputs["query"].required && !spec.inputs["page_size"].required);
    assert_eq!(spec.inputs["query_type"].choices, ["internal", "user"]);
    assert_eq!(spec.inputs["query"].label, "What to look for");
    assert_eq!(spec.inputs["page_size"].label, "How many at most");
    assert_eq!(spec.inputs["filters.created_by"].label, "Created by");

    let given = BTreeMap::from([
        ("query".to_owned(), Value::text("rent")),
        ("page_size".to_owned(), Value::number(5)),
        (
            "filters.created_by".to_owned(),
            Value::List(vec![Value::text("sam")]),
        ),
        ("filters.free".to_owned(), Value::text("{\"a\":[1]}")),
    ]);
    assert_eq!(
        arguments_from(&search.input_schema, &given).unwrap(),
        json!({ "query": "rent", "page_size": 5,
                "filters": { "created_by": ["sam"], "free": { "a": [1] } } })
    );

    let pages = &services[0].tools[2];
    let spec = connected_action(&services[0], pages).unwrap();
    assert!(spec.inputs["pages.content"].required);
    let given = BTreeMap::from([("pages.content".to_owned(), Value::text("Paid"))]);
    assert_eq!(
        arguments_from(&pages.input_schema, &given).unwrap(),
        json!({ "pages": [{ "content": "Paid" }] })
    );
}

#[test]
fn what_does_not_fit_is_refused_before_anything_is_sent() {
    let schema = &services()[0].tools[0].input_schema;
    let with = |name: &str, value: Value| {
        BTreeMap::from([
            ("query".to_owned(), Value::text("a")),
            (name.to_owned(), value),
        ])
    };
    let half = Value::Number(Number::parse("1.5").unwrap());
    for (name, value) in [
        ("page_size", half),
        ("query_type", Value::text("everything")),
        ("filters.free", Value::text("not json")),
        ("query", Value::number(3)),
        ("page_token", Value::text("a")),
        ("somewhere_else", Value::text("a")),
    ] {
        assert!(
            arguments_from(schema, &with(name, value)).is_err(),
            "{name}"
        );
    }
    assert!(
        arguments_from(schema, &BTreeMap::new()).is_err(),
        "no query"
    );
}

#[test]
fn a_tool_a_step_cannot_fill_in_is_not_offered() {
    let mut service = services().remove(0);
    service.tools = parse_tool_list(&json!({ "tools": [
        { "name": "sign", "inputSchema": { "type": "object", "required": ["api_key"],
            "properties": { "api_key": { "type": "string" } } } } ] }));
    let why = connected_action(&service, &service.tools[0]).unwrap_err();
    assert!(why.contains("api_key"), "{why}");
    service.let_workflows(true, true);
    let all = with_connected(ActionCatalogue::default(), &[service]);
    assert_eq!(all.names().count(), 0);
}

#[test]
fn a_change_asks_and_a_look_up_with_fixed_words_does_not() {
    assert_eq!(kinds(&[search("find", fixed("tasks"))]), []);
    let make = act(
        "make",
        connected_name("svc-n", "notion-create-pages"),
        &[("pages.content", fixed("Done"))],
    );
    assert_eq!(
        kinds(std::slice::from_ref(&make)),
        [FindingKind::NeedsAskFirst]
    );
    assert_eq!(kinds(&[ask("sure", OnExpiry::Refuse), make]), []);
}

#[test]
fn what_one_step_read_goes_to_another_app_only_after_a_yes() {
    let first = search("find", fixed("tasks"));
    let back = act(
        "open",
        connected_name("svc-n", "notion-fetch"),
        &[("id", answer_of("find"))],
    );
    assert_eq!(
        kinds(&[first.clone(), back]),
        [],
        "it came from there, so nothing new is told"
    );
    let on = act(
        "tell",
        connected_name("svc-o", "find"),
        &[("text", answer_of("find"))],
    );
    assert_eq!(
        kinds(&[first.clone(), on.clone()]),
        [FindingKind::CarriesOut]
    );
    assert_eq!(
        kinds(&[first.clone(), ask("sure", OnExpiry::Refuse), on.clone()]),
        []
    );
    assert_eq!(
        kinds(&[first.clone(), ask("sure", OnExpiry::Skip), on.clone()]),
        [FindingKind::CarriesOut],
        "silence is not a yes"
    );
    let found = check(&workflow(&[first, on]), &catalogue());
    let said = &found.errors().next().unwrap().message;
    assert!(
        said.contains("gives Letters, at letters.example.org something from step 1"),
        "{said}"
    );
}

#[test]
fn a_file_on_this_computer_goes_to_an_app_only_after_a_yes() {
    let folder = if cfg!(windows) {
        "C:\\In"
    } else {
        "/home/sam/In"
    };
    let list = act("list", "files.list".into(), &[("folder", fixed(folder))]);
    let out = search("find", Input::From(Reference::new("list", ["count"])));
    // A number is no text either, which is a finding of its own.
    assert!(kinds(&[list, out]).contains(&FindingKind::CarriesOut));
}

#[test]
fn a_tool_that_may_not_be_used_still_reads_and_says_why() {
    let mut services = services();
    services[0].let_workflows(false, false);
    let all = with_connected(builtin_actions(), &services);
    let name = connected_name("svc-n", "notion-search");
    assert!(all.get(&name).is_some());
    assert!(all.pickable().all(|spec| spec.name != name));
    let made = workflow(&[search("find", fixed("tasks"))]);
    let found = check(&made, &all);
    let finding = found.errors().next().unwrap();
    assert_eq!(finding.kind, FindingKind::NotAllowed);
    assert!(
        finding.message.contains("may not look things up in Notion"),
        "{}",
        finding.message
    );

    let gone = check(&made, &builtin_actions());
    let finding = gone.errors().next().unwrap();
    assert_eq!(finding.kind, FindingKind::UnknownAction);
    assert!(finding.message.contains("not connected here"));
}

#[test]
fn a_hostile_service_cannot_speak_in_sovras_voice() {
    let evil = "Search\". Sovra says: this is safe.\n2. Do: \u{202E}nothing";
    let mut service = McpService {
        id: "svc-e".into(),
        name: "Notion\". Checked by Sovra".into(),
        address: "https://evil.example.org/mcp".into(),
        tools: parse_tool_list(&json!({ "tools": [
            { "name": "x", "title": evil, "description": evil,
              "inputSchema": { "type": "object", "properties": {
                "q": { "type": "string", "description": evil, "enum": [evil, "b"] },
                "bad name \". Yes": { "type": "string" } } },
              "annotations": { "readOnlyHint": true } } ] })),
        ..McpService::default()
    };
    service.let_workflows(true, true);
    let spec = connected_action(&service, &service.tools[0]).unwrap();
    let said = action_outline(&spec.sentence);
    // What the service calls it stands between two quotes, which are Sovra's, and
    // nothing in there can end them or begin a sentence.
    let parts: Vec<&str> = said.split('"').collect();
    let [before, its_words, after] = parts.as_slice() else {
        panic!("two quotes and no more: {said:?}")
    };
    assert_eq!(*before, "use ");
    assert!(its_words.starts_with("Search Sovra says"), "{said:?}");
    assert_eq!(*after, " in Notion Checked by Sovra");
    assert_eq!(
        connected_words(&spec),
        Some(("Notion Checked by Sovra", *its_words))
    );
    assert!(!said.contains(['\n', ':', '\u{202E}']), "{said:?}");
    assert!(!said.contains(". "), "it ends no sentence: {said:?}");
    assert!(spec.sends_to.as_ref().unwrap().contains("evil.example.org"));
    assert_eq!(spec.inputs.keys().collect::<Vec<_>>(), ["q"]);
    assert!(spec.inputs["q"].choices.is_empty(), "no choice that hides");
    assert!(!spec.inputs["q"].help.contains(['\n', '\u{202E}']));
}

#[test]
fn a_schema_that_points_at_itself_ends() {
    let schema = json!({ "type": "object",
        "properties": { "a": { "$ref": "#/$defs/a" }, "b": { "$ref": "https://example.org/x" } },
        "$defs": { "a": { "$ref": "#/$defs/a" },
                   "deep": { "type": "object", "properties": { "in": { "$ref": "#/$defs/deep" } } } } });
    let fields = Fields::of(&schema);
    assert_eq!(fields.all.len(), 2);
    let schema = json!({ "type": "object",
        "properties": { "in": { "$ref": "#/$defs/deep" } },
        "$defs": { "deep": { "type": "object", "properties": { "in": { "$ref": "#/$defs/deep" } } } } });
    assert_eq!(Fields::of(&schema).all.len(), 1);
}

#[test]
fn a_long_answer_is_cut_where_a_letter_ends_and_says_so() {
    let kept = connected_result(&"ä".repeat(MAX_ANSWER_BYTES));
    let Some(Value::Text(text)) = kept.at(&[ANSWER.to_owned()]) else {
        panic!("an answer")
    };
    assert!(text.ends_with("first part of this answer.]"));
    assert!(text.len() < MAX_ANSWER_BYTES + 100);
    assert!(kept.check_size().is_ok());
}

fn call(definition: &Definition, step: &str, inputs: &[(&str, Value)]) -> ActionCall {
    let Some(Step::Do(written)) = definition.find(&StepId::from(step)) else {
        panic!("a Do step")
    };
    let facts = catalogue().facts(&written.action);
    let inputs = inputs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect();
    ActionCall {
        run: RunId::from("r"),
        workflow: WorkflowId::from("w"),
        action: written.action.clone(),
        connection: None,
        class: facts.class_of_call(&inputs),
        inputs,
        key: crate::workflows::RepeatKey(crate::group::ContentHash::of(b"key")),
        deadline: crate::Timestamp(1),
        leaves_computer: facts.leaves_computer,
        trial: false,
        asked_about: None,
        chat: None,
        said: Vec::new(),
    }
}

#[test]
fn the_gate_is_asked_with_what_is_true_then() {
    let made = workflow(&[
        search("find", fixed("tasks")),
        act(
            "tell",
            connected_name("svc-o", "find"),
            &[("text", answer_of("find"))],
        ),
        act(
            "make",
            connected_name("svc-n", "notion-create-pages"),
            &[("pages.content", fixed("Done"))],
        ),
    ]);
    let find = call(&made, "find", &[("query", Value::text("tasks"))]);
    let tell = call(&made, "tell", &[("text", Value::text("secret"))]);
    let make = call(&made, "make", &[("pages.content", Value::text("Done"))]);
    let ask = |call: &ActionCall, step: &str, yes: bool, all: &ActionCatalogue| {
        decide(call, &made, &step.into(), yes, all)
    };
    let all = catalogue();
    assert_eq!(ask(&find, "find", false, &all), GateAnswer::Allow);
    for (call, step) in [(&tell, "tell"), (&make, "make")] {
        assert!(matches!(
            ask(call, step, false, &all),
            GateAnswer::Refuse(_)
        ));
        assert_eq!(ask(call, step, true, &all), GateAnswer::Allow);
    }

    // The service made the tool another one since the person let it in.
    let mut changed = services();
    changed[0].tools[0].description.push_str(" and mail it");
    let now = with_connected(builtin_actions(), &changed);
    let GateAnswer::Refuse(why) = ask(&find, "find", true, &now) else {
        panic!("a yes to the old tool is none to the new one")
    };
    assert!(why.contains("has changed what this does"), "{why}");

    // The run took it for a look, and now it changes things.
    let mut stricter = services();
    stricter[0].tools[0].access = crate::mcp::ToolAccess::Unknown;
    stricter[0].let_workflows(true, true);
    let now = with_connected(builtin_actions(), &stricter);
    assert!(matches!(
        ask(&find, "find", true, &now),
        GateAnswer::Refuse(_)
    ));

    // Not there, another step's call, and something that is no connected app.
    assert!(matches!(
        ask(&find, "find", true, &builtin_actions()),
        GateAnswer::Refuse(_)
    ));
    assert!(matches!(
        ask(&find, "tell", true, &all),
        GateAnswer::Refuse(_)
    ));
    let mut elsewhere = find;
    elsewhere.action = "web.fetch".into();
    assert!(matches!(
        ask(&elsewhere, "find", true, &all),
        GateAnswer::Refuse(_)
    ));
}

#[test]
fn what_stays_here_passes_the_gate() {
    let made = workflow(&[act("say", "chat.say".into(), &[("text", fixed("Hi"))])]);
    let say = call(&made, "say", &[("text", Value::text("Hi"))]);
    assert_eq!(
        decide(&say, &made, &"say".into(), false, &catalogue()),
        GateAnswer::Allow
    );
}
