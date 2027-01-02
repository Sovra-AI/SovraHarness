//! The knowledge tool server: what it answers, and who it answers.

use std::sync::Arc;

use serde_json::{Value, json};
use sovra_core::{
    Episode, EpisodeId, FactId, MemoryCandidate, MemoryClaim, MemoryError, MemoryExtractedChunk,
    MemoryInput, MemoryJob, MemoryPolicy, MemoryStore, NewEpisode, NewFact, RecallQuery,
    RecalledFact, Timestamp,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{Asked, Knowledge, Server, Talk, route};
use crate::code::Report;
use crate::code::agents::mark;
use crate::code::store::Book;
use crate::remembering::MemoryControl;
use sovra_core::chat_group::{FromGroup, SeenBy};
use sovra_core::code::PermissionMode;
use sovra_core::group::GroupId;

fn unused<T>() -> Result<T, MemoryError> {
    Err(MemoryError::Backend("not used by this test".into()))
}

/// A store nothing is saved in; the searches here never reach it.
pub(in crate::code) struct Empty;

#[async_trait::async_trait]
impl MemoryStore for Empty {
    async fn health(&self) -> Result<(), MemoryError> {
        Ok(())
    }
    async fn memory_policy(&self) -> Result<MemoryPolicy, MemoryError> {
        Ok(MemoryPolicy {
            enabled: true,
            generation: 0,
        })
    }
    async fn set_memory_enabled(&self, _: bool) -> Result<MemoryPolicy, MemoryError> {
        unused()
    }
    async fn enqueue_memory(&self, _: MemoryInput) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn claim_memory(&self, _: Timestamp) -> Result<Option<MemoryClaim>, MemoryError> {
        unused()
    }
    async fn save_memory_extraction(
        &self,
        _: &MemoryClaim,
        _: &MemoryExtractedChunk,
        _: Timestamp,
    ) -> Result<(), MemoryError> {
        unused()
    }
    async fn complete_memory(
        &self,
        _: &MemoryClaim,
        _: Vec<MemoryCandidate>,
        _: &str,
        _: Timestamp,
    ) -> Result<Vec<FactId>, MemoryError> {
        unused()
    }
    async fn fail_memory(&self, _: &MemoryClaim, _: &str, _: Timestamp) -> Result<(), MemoryError> {
        unused()
    }
    async fn memory_job(&self, _: &EpisodeId) -> Result<MemoryJob, MemoryError> {
        unused()
    }
    async fn record_episode(&self, _: NewEpisode) -> Result<EpisodeId, MemoryError> {
        unused()
    }
    async fn episode(&self, _: &EpisodeId) -> Result<Episode, MemoryError> {
        unused()
    }
    async fn recent_episodes(&self, _: &str, _: usize) -> Result<Vec<Episode>, MemoryError> {
        unused()
    }
    async fn save_fact(&self, _: NewFact) -> Result<FactId, MemoryError> {
        unused()
    }
    async fn invalidate_fact(&self, _: &FactId, _: Timestamp) -> Result<(), MemoryError> {
        unused()
    }
    async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledFact>, MemoryError> {
        Ok(Vec::new())
    }
}

/// Knowledge with remembering never switched on, as on a fresh install.
fn knowledge() -> Knowledge {
    Knowledge::new(Arc::new(Empty), MemoryControl::new(), None)
}

/// [`route`] on a computer that remembers.
fn ask(message: &Value) -> Asked {
    route(message, true)
}

async fn server() -> Server {
    let (events, _seen) = async_channel::unbounded::<sovra_core::Event>();
    let (reports, _reported) = async_channel::unbounded();
    Server::start(
        Some(knowledge()),
        events.into(),
        reports,
        &tokio::runtime::Handle::current(),
    )
    .await
    .expect("server")
}

#[tokio::test]
async fn every_session_has_its_own_secret_and_is_known_by_it() {
    let server = server().await;
    let (one, two) = (
        server.tool_for("one", "/code/site").expect("a secret"),
        server.tool_for("two", "/code/site").expect("a secret"),
    );
    assert_ne!(one.bearer, two.bearer);
    assert_eq!(
        server
            .tool_for("one", "/code/site")
            .expect("a secret")
            .bearer,
        one.bearer
    );
    let session = |given: &str| server.offers.session(given).map(|asker| asker.session_id);
    assert_eq!(session(&one.bearer).as_deref(), Some("one"));
    assert_eq!(session(&two.bearer).as_deref(), Some("two"));
    assert_eq!(session(""), None);
    assert_eq!(session("one"), None);
}

#[test]
fn the_server_offers_the_search_and_the_way_to_other_agents() {
    let Asked::Reply(hello) = ask(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-11-25", "capabilities": {} },
    })) else {
        panic!("initialize is answered");
    };
    assert_eq!(hello["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(hello["result"]["serverInfo"]["name"], "sovra");
    assert!(hello["result"]["capabilities"]["tools"].is_object());

    let Asked::Reply(listed) = ask(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
    else {
        panic!("tools/list is answered");
    };
    let tools = listed["result"]["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(names, ["search_knowledge", "list_agents", "message_agent"]);
    let Asked::Reply(without) = route(
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        false,
    ) else {
        panic!("tools/list is answered");
    };
    assert_eq!(without["result"]["tools"].as_array().map(Vec::len), Some(2));
    assert_eq!(tools[0]["name"], "search_knowledge");
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["query"]));
}

#[test]
fn messages_are_routed_without_guessing() {
    assert_eq!(
        ask(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
        Asked::Nothing
    );
    assert_eq!(
        ask(&json!({ "jsonrpc": "2.0", "id": 9, "result": {} })),
        Asked::Nothing
    );
    assert_eq!(
        ask(&json!({
            "jsonrpc": "2.0", "id": "a", "method": "tools/call",
            "params": { "name": "search_knowledge", "arguments": { "query": "tabs or spaces", "limit": 3 } },
        })),
        Asked::Search {
            id: json!("a"),
            query: "tabs or spaces".into(),
            limit: 3,
        }
    );
    let Asked::Search { limit, .. } = ask(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "search_knowledge", "arguments": { "query": "x" } },
    })) else {
        panic!("a search");
    };
    assert_eq!(limit, sovra_core::code::DEFAULT_KNOWLEDGE_LIMIT);

    let reply = |message: Value| match ask(&message) {
        Asked::Reply(reply) => reply,
        other => panic!("expected a reply, got {other:?}"),
    };
    let no_query = reply(json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "search_knowledge", "arguments": {} },
    }));
    assert_eq!(no_query["result"]["isError"], true);
    let other_tool = reply(json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "delete_everything" },
    }));
    assert_eq!(other_tool["error"]["code"], -32602);
    let unknown = reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/list" }));
    assert_eq!(unknown["error"]["code"], -32601);
    assert_eq!(
        reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))["result"],
        json!({})
    );
}

#[tokio::test]
async fn a_search_with_remembering_off_says_so_instead_of_failing() {
    let (events, _seen) = async_channel::unbounded::<sovra_core::Event>();
    let (reports, _reported) = async_channel::unbounded();
    let talk = Talk {
        session_id: "one".into(),
        events: events.into(),
        reports,
    };
    let asker = knowledge().for_session("/code/site", talk);
    assert!((asker.search("my editor", 5).await).is_ok_and(|text| text.contains("switched off")));
    assert!(asker.search("   ", 5).await.is_err());
}

fn session(id: &str, folder: &str) -> sovra_core::code::CodeSessionSummary {
    serde_json::from_value(json!({
        "id": id, "title": id, "folder": folder, "mode": PermissionMode::Manual,
        "archived": false,
    }))
    .expect("a session")
}

/// Agents that work on one project read what each other write, so they hold one group's
/// notes together. One that holds another group's is left as it is.
#[test]
fn a_session_holds_one_groups_notes_and_so_do_those_it_writes_to() {
    let from = |group: u8, seen_by: SeenBy| FromGroup {
        group: GroupId([group; 32]),
        seen_by,
    };
    let (family, work) = (from(1, SeenBy::Everyone), from(2, SeenBy::Everyone));
    let legal = from(1, SeenBy::Me);
    let mut book = Book::default();
    book.sessions = vec![
        session("one", "/code/site"),
        session("two", "/code/site"),
        session("other", "/code/home"),
    ];
    assert!(!mark(&mut book, "gone", family));
    assert!(mark(&mut book, "one", family));
    let marks = |book: &Book| {
        (book.notes_from.iter())
            .map(|(id, from)| (id.clone(), *from))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        marks(&book),
        [("one".into(), family), ("two".into(), family)]
    );
    // The other group is refused for both, and nothing changes.
    assert!(!mark(&mut book, "two", work));
    assert_eq!(marks(&book).len(), 2);
    // Notes that fewer people can read: what holds both is for those few.
    assert!(mark(&mut book, "two", legal));
    assert_eq!(marks(&book), [("one".into(), legal), ("two".into(), legal)]);
    // A new session is clean, and does not take over what the first two hold.
    book.sessions.push(session("new", "/code/site"));
    assert!(mark(&mut book, "new", work));
    assert_eq!(book.notes_from["new"], work);
    assert_eq!(book.notes_from["one"], legal);
    assert!(!book.notes_from.contains_key("other"));
    // Kept on disk, and a book from before this loads.
    let saved = serde_json::to_string(&book).expect("json");
    let read: Book = serde_json::from_str(&saved).expect("a book");
    assert_eq!(read.notes_from, book.notes_from);
    assert!(!serde_json::to_string(&Book::default()).is_ok_and(|json| json.contains("notes_from")));
}

/// A coding session works in a folder, and the folder is what says which group it is
/// for. The coding agent asks over the local server, so this is asked there too.
#[tokio::test]
async fn a_coding_session_gets_the_notes_of_its_projects_one_group_only() {
    use sovra_core::group::Space;
    use sovra_core::projects::{ProjectBook, SharedPlace};
    let (family, work) = (GroupId([1; 32]), GroupId([2; 32]));
    let mut book = ProjectBook::default();
    for (id, folder, group) in [
        ("home", "/code/home", Some(family)),
        ("site", "/code/site", Some(work)),
        // A folder that projects of two groups are both about.
        ("both-home", "/code/both", Some(family)),
        ("both-site", "/code/both", Some(work)),
        ("own", "/code/own", None),
        // One that a shared and a private project are both about.
        ("mixed", "/code/mixed", Some(family)),
        ("mixed-own", "/code/mixed", None),
    ] {
        book.create(id, id, Timestamp(1)).expect("created");
        if let Some(group) = group {
            let place = SharedPlace::new(group, Space::Group, id);
            (book.add_shared_place(id, place, Timestamp(1))).expect("shared");
        }
        let mut project = book.get(id).expect("there").clone();
        project.code_projects = vec![folder.into()];
        book.put(project);
    }
    let control = MemoryControl::new();
    control.publish(true, None, false);
    control.projects().set(book);
    let groups = crate::groups::GroupKnowledge::holding(&[
        (family, "Family", "boiler serviced by zebra lantern"),
        (work, "Work", "boiler serviced by copper falcon"),
    ])
    .await;
    let (events, _seen) = async_channel::unbounded::<sovra_core::Event>();
    let (reports, reported) = async_channel::unbounded();
    // Stands in for the sessions: each folder has one, named after it.
    let mut sessions = tokio::task::JoinSet::new();
    sessions.spawn(async move {
        let mut book = Book::default();
        while let Ok(report) = reported.recv().await {
            if let Report::NotesWanted {
                session_id,
                from,
                reply,
            } = report
            {
                book.sessions.push(session(&session_id, &session_id));
                let _ = reply.send(mark(&mut book, &session_id, from));
            }
        }
    });
    let server = Server::start(
        Some(Knowledge::new(Arc::new(Empty), control, None).with_groups(groups)),
        events.into(),
        reports,
        &tokio::runtime::Handle::current(),
    )
    .await
    .expect("server");
    for (folder, in_it) in [
        ("/code/home", Some("zebra lantern")),
        ("/code/site", Some("copper falcon")),
        ("/code/both", None),
        ("/code/own", None),
        ("/code/mixed", None),
        ("/code/nobody-knows", None),
    ] {
        let tool = server.tool_for(folder, folder).expect("a secret");
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": super::TOOL, "arguments": { "query": "boiler" } },
        })
        .to_string();
        let (status, said) = http(
            &server,
            post(&server, "127.0.0.1:{port}", &tool.bearer, &call),
        )
        .await;
        assert!(status.contains("200"), "{folder}: {status}");
        for words in ["zebra lantern", "copper falcon"] {
            assert_eq!(
                said.contains(words),
                in_it == Some(words),
                "{words} in {folder}: {said}"
            );
        }
    }
}

/// Sends one raw HTTP request and returns the status line and body.
async fn http(server: &Server, request: String) -> (String, String) {
    let mut stream = tokio::net::TcpStream::connect(server.address)
        .await
        .expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.expect("read");
    let status = answer.lines().next().unwrap_or_default().to_owned();
    let body = answer
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    (status, body)
}

fn post(server: &Server, host: &str, token: &str, body: &str) -> String {
    format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .replace("{port}", &server.address.port().to_string())
}

#[tokio::test]
async fn only_a_program_given_the_address_and_the_secret_can_search() {
    let server = server().await;
    let tool = server.tool_for("one", "/code/site").expect("a secret");
    assert_eq!(tool.name, "sovra");
    assert!(tool.url.starts_with("http://127.0.0.1:") && tool.url.ends_with("/mcp"));
    assert_eq!(tool.bearer.len(), 64);
    let host = format!("127.0.0.1:{}", server.address.port());
    let call = json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": { "name": "search_knowledge", "arguments": { "query": "my editor" } },
    })
    .to_string();

    let (status, body) = http(&server, post(&server, &host, &tool.bearer, &call)).await;
    assert!(status.contains("200"), "{status}");
    let answer: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(answer["id"], 7);
    assert_eq!(answer["result"]["isError"], false);
    assert!(
        answer["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("switched off"))
    );

    let (status, body) = http(&server, post(&server, &host, "wrong", &call)).await;
    assert!(status.contains("401"), "{status}");
    assert!(body.is_empty(), "nothing is said to a stranger");

    let (status, _) = http(
        &server,
        post(&server, "evil.example:{port}", &tool.bearer, &call),
    )
    .await;
    assert!(status.contains("403"), "{status}");

    let notification =
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string();
    let (status, _) = http(&server, post(&server, &host, &tool.bearer, &notification)).await;
    assert!(status.contains("202"), "{status}");

    let (status, _) = http(&server, post(&server, &host, &tool.bearer, "[1, 2]")).await;
    assert!(status.contains("400"), "{status}");
    let (status, _) = http(&server, post(&server, &host, &tool.bearer, "not json")).await;
    assert!(status.contains("400"), "{status}");

    let get = format!(
        "GET /mcp HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {}\r\n\r\n",
        tool.bearer
    );
    assert!(http(&server, get).await.0.contains("405"));
    let elsewhere = format!(
        "POST /other HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {}\r\nContent-Length: 2\r\n\r\n{{}}",
        tool.bearer
    );
    assert!(http(&server, elsewhere).await.0.contains("404"));
}
