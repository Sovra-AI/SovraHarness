//! What real services answer, and what a person then reads.

use serde_json::json;

use super::*;

/// Monday 28 December 2026, at noon.
const NOW: Timestamp = Timestamp(1_798_459_200_000);

fn read(answer: &str) -> Gave {
    readable_answer(answer, &LocalZone::utc(), NOW)
}

fn read_form(form: &Json) -> Gave {
    read(&form.to_string())
}

/// A table as lines of text, which is easier to compare than rows.
fn table(gave: &Gave) -> Vec<String> {
    match gave {
        Gave::Table { columns, rows, .. } => std::iter::once(columns)
            .chain(rows)
            .map(|row| row.join(" | "))
            .collect(),
        Gave::Said { .. }
        | Gave::Words { .. }
        | Gave::List { .. }
        | Gave::Fields(_)
        | Gave::Nothing(_) => panic!("no table: {gave:?}"),
    }
}

fn fields(gave: &Gave) -> Vec<String> {
    match gave {
        Gave::Fields(fields) => fields
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect(),
        Gave::Said { .. }
        | Gave::Words { .. }
        | Gave::List { .. }
        | Gave::Table { .. }
        | Gave::Nothing(_) => panic!("no fields: {gave:?}"),
    }
}

fn words(gave: &Gave) -> &str {
    match gave {
        Gave::Words { text, .. } => text,
        Gave::Said { .. }
        | Gave::List { .. }
        | Gave::Table { .. }
        | Gave::Fields(_)
        | Gave::Nothing(_) => panic!("no text: {gave:?}"),
    }
}

fn notion_page(id: &str, task: &str, due: Option<&str>, done: bool) -> Json {
    json!({
        "object": "page",
        "id": id,
        "created_time": "2026-12-01T08:14:00.000Z",
        "last_edited_time": "2026-12-20T19:02:00.000Z",
        "created_by": { "object": "user", "id": "9f1d2c3b-1111-4222-8333-444455556666" },
        "cover": null,
        "icon": { "type": "emoji", "emoji": "x" },
        "parent": { "type": "data_source_id", "data_source_id": "0a1b2c3d-1111-4222-8333-444455556666" },
        "archived": false,
        "in_trash": false,
        "properties": {
            "Done": { "id": "a%3Bc", "type": "checkbox", "checkbox": done },
            "Due": { "id": "b%3Dd", "type": "date", "date": due.map(|due| json!({
                "start": due, "end": null, "time_zone": null
            })) },
            "Files": { "id": "x", "type": "files", "files": [] },
            "Task": { "id": "title", "type": "title", "title": [
                { "type": "text", "text": { "content": task, "link": null },
                  "annotations": { "bold": false, "color": "default" },
                  "plain_text": task, "href": null }
            ] }
        },
        "url": "https://www.notion.so/Send-the-invoice-9f1d2c3b111142228333444455556666",
        "public_url": null
    })
}

#[test]
fn a_notion_database_is_a_table_of_what_a_person_wrote_in_it() {
    let answer = json!({
        "object": "list",
        "results": [
            notion_page("1f1d2c3b-1111-4222-8333-444455556666", "Send the invoice to Acme", Some("2026-12-29"), false),
            notion_page("2f1d2c3b-1111-4222-8333-444455556666", "Book the plumber", Some("2026-12-31"), false),
            notion_page("3f1d2c3b-1111-4222-8333-444455556666", "Water the plants", Some("2027-01-02"), true),
            notion_page("4f1d2c3b-1111-4222-8333-444455556666", "Call Mum", None, false),
        ],
        "next_cursor": null,
        "has_more": false,
        "type": "page_or_data_source",
        "request_id": "5f1d2c3b-1111-4222-8333-444455556666"
    });
    assert_eq!(
        table(&read_form(&answer)),
        [
            "Task | Due | Done",
            "Send the invoice to Acme | Tue 29 Dec | No",
            "Book the plumber | Thu 31 Dec | No",
            "Water the plants | Sat 2 Jan | Yes",
            "Call Mum |  | No",
        ]
    );
}

#[test]
fn a_notion_search_names_the_pages_and_nothing_a_program_needs() {
    let answer = json!({
        "results": [
            { "id": "1f1d2c3b-1111-4222-8333-444455556666", "title": "Tasks", "type": "page",
              "url": "https://www.notion.so/1f1d2c3b111142228333444455556666",
              "highlight": "", "timestamp": "2026-12-20T19:02:00.000Z" },
            { "id": "2f1d2c3b-1111-4222-8333-444455556666", "title": "House", "type": "page",
              "url": "https://www.notion.so/2f1d2c3b111142228333444455556666",
              "highlight": "", "timestamp": "2026-12-21T19:02:00.000Z" }
        ],
        "type": "workspace_search"
    });
    assert_eq!(
        read_form(&answer),
        Gave::List {
            items: vec!["Tasks".to_owned(), "House".to_owned()],
            total: 2
        }
    );
}

#[test]
fn a_page_with_marks_round_its_parts_is_read_as_its_words() {
    let answer = json!({
        "metadata": { "type": "page" },
        "title": "Shopping",
        "url": "https://www.notion.so/1f1d2c3b111142228333444455556666",
        "text": "<page url=\"https://www.notion.so/1f\">\n<properties>\n{\"title\":\"Shopping\"}\n</properties>\n<content>\n- Milk\n- Bread and something for the weekend, if there is anything good left by then\n</content>\n</page>"
    });
    let gave = read_form(&answer);
    assert!(words(&gave).contains("- Milk\n- Bread"), "{gave:?}");
    assert!(!words(&gave).contains('<'), "{gave:?}");
}

#[test]
fn an_answer_in_blocks_of_text_is_read_as_what_the_blocks_hold() {
    let inside = json!({ "results": [
        { "id": 1, "name": "Kim", "email": "kim@example.com" },
        { "id": 2, "name": "Sam", "email": "sam@example.com" }
    ] });
    let blocks =
        json!({ "content": [{ "type": "text", "text": inside.to_string() }], "isError": false });
    let expected = [
        "Name | Email",
        "Kim | kim@example.com",
        "Sam | sam@example.com",
    ];
    assert_eq!(table(&read_form(&blocks)), expected);
    // The same as text that holds the form, and as the form in a fence.
    assert_eq!(table(&read_form(&json!(inside.to_string()))), expected);
    assert_eq!(
        table(&read(&format!(
            "Found 2 people:\n\n```json\n{inside:#}\n```"
        ))),
        expected
    );
    assert_eq!(
        table(&read(&format!("Found 2 people:\n{inside}"))),
        expected
    );
}

#[test]
fn a_list_of_issues_shows_what_they_are_and_how_they_stand() {
    // GitHub.
    let github = json!({ "total_count": 2, "incomplete_results": false, "items": [
        { "id": 2_481_029_110_i64, "node_id": "I_kwDOABCD1234567", "number": 42,
          "title": "The window opens twice", "state": "open",
          "html_url": "https://github.com/x/y/issues/42",
          "user": { "login": "kim", "id": 1, "avatar_url": "https://x/y.png" },
          "labels": [{ "id": 1, "name": "bug", "color": "ff0000" }],
          "created_at": "2026-12-20T10:30:00Z", "body": "It does so every time I press the button twice in a row, and also when I hold it down for long enough." },
        { "id": 2_481_029_111_i64, "node_id": "I_kwDOABCD1234568", "number": 43,
          "title": "Text is cut off", "state": "closed",
          "html_url": "https://github.com/x/y/issues/43",
          "user": { "login": "sam", "id": 2, "avatar_url": "https://x/z.png" },
          "labels": [], "created_at": "2026-12-21T10:30:00Z", "body": null }
    ] });
    let shown = table(&read_form(&github));
    assert!(shown[0].starts_with("Title | State"), "{shown:?}");
    assert!(
        shown[1].starts_with("The window opens twice | open"),
        "{shown:?}"
    );
    // Linear: a list inside a list inside what was asked.
    let linear = json!({ "data": { "issues": { "nodes": [
        { "id": "1f1d2c3b-1111-4222-8333-444455556666", "identifier": "SOV-12", "title": "Fix it",
          "state": { "id": "2f1d2c3b-1111-4222-8333-444455556666", "name": "In Progress" }, "dueDate": "2026-12-30",
          "assignee": { "displayName": "Kim" } }
    ], "pageInfo": { "hasNextPage": false, "endCursor": "abc" } } } });
    assert_eq!(
        table(&read_form(&linear)),
        ["Title | Due | State", "Fix it | Wed 30 Dec | In Progress"]
    );
    // Jira keeps them in "fields".
    let jira = json!({ "issues": [
        { "key": "AB-1", "id": "10001", "self": "https://x.atlassian.net/rest/api/3/issue/10001",
          "fields": { "summary": "Write the letter", "status": { "name": "To Do", "id": "3" },
                      "duedate": "2026-12-29", "assignee": null } }
    ], "maxResults": 50, "startAt": 0 });
    assert_eq!(
        table(&read_form(&jira)),
        [
            "Summary | Due | Status",
            "Write the letter | Tue 29 Dec | To Do"
        ]
    );
}

#[test]
fn a_calendar_shows_when_each_thing_is() {
    let answer = json!({ "kind": "calendar#events", "etag": "\"p33g\"", "summary": "Mine",
        "timeZone": "UTC", "items": [
        { "kind": "calendar#event", "etag": "\"1\"", "id": "7abc", "status": "confirmed",
          "htmlLink": "https://www.google.com/calendar/event?eid=x", "summary": "Dentist",
          "start": { "dateTime": "2026-12-29T09:30:00Z", "timeZone": "UTC" },
          "end": { "dateTime": "2026-12-29T10:00:00Z", "timeZone": "UTC" } },
        { "kind": "calendar#event", "etag": "\"2\"", "id": "8abc", "status": "confirmed",
          "summary": "Holiday", "start": { "date": "2026-12-31" }, "end": { "date": "2027-01-01" } }
    ] });
    let shown = table(&read_form(&answer));
    assert!(shown[0].starts_with("Summary | Start"), "{shown:?}");
    assert!(
        shown[1].starts_with("Dentist | Tue 29 Dec, 9:30"),
        "{shown:?}"
    );
    assert!(shown[2].starts_with("Holiday | Thu 31 Dec"), "{shown:?}");
}

#[test]
fn a_sheet_keeps_the_names_of_its_columns() {
    let answer = json!({ "range": "Sheet1!A1:C3", "majorDimension": "ROWS", "values": [
        ["Item", "Price"], ["Tea", "4.20"], ["Biscuits"]
    ] });
    assert_eq!(
        table(&read_form(&answer)),
        ["Item | Price", "Tea | 4.20", "Biscuits | "]
    );
}

#[test]
fn a_time_is_said_on_the_persons_own_clock_and_a_far_one_with_its_year() {
    let zone = LocalZone::fixed_offset(240);
    let answer = json!([
        { "name": "Soon", "due": "2026-12-28T21:15:00Z" },
        { "name": "Late", "due": "2028-02-29" },
        { "name": "Counted", "due": 1_798_459_200 },
        { "name": "Counted finer", "due": 1_798_459_200_000_i64 },
        { "name": "No day at all", "due": "2027-02-31" }
    ])
    .to_string();
    assert_eq!(
        table(&readable_answer(&answer, &zone, NOW)),
        [
            "Name | Due",
            "Soon | Tue 29 Dec, 1:15",
            "Late | Tue 29 Feb 2028",
            "Counted | Mon 28 Dec, 16:00",
            "Counted finer | Mon 28 Dec, 16:00",
            "No day at all | 2027-02-31",
        ]
    );
}

#[test]
fn one_thing_is_its_parts_with_their_names() {
    let answer = json!({
        "id": "cus_9sX8d7f6g5h4j3k2", "object": "customer", "name": "Acme", "email": "hello@acme.example",
        "balance": 1250, "currency": "eur", "created": 1_798_459_200, "livemode": false,
        "metadata": {}, "address": { "line1": "1 High Street", "city": "Leeds" }, "default_source": null
    });
    // The name comes first. The rest keeps the order the service sent, which the whole
    // app reads as it was written and this crate by itself reads by the alphabet.
    let mut shown = fields(&read_form(&answer));
    assert_eq!(shown[0], "Name: Acme");
    shown[1..].sort();
    assert_eq!(
        shown[1..],
        [
            "Balance: 1250",
            "Created: Mon 28 Dec, 12:00",
            "Currency: eur",
            "Email: hello@acme.example",
            "Livemode: No",
        ]
    );
    // One that is wrapped is the same thing.
    let wrapped = json!({ "data": { "item": { "name": "Tea", "price": 4.2 } } });
    assert_eq!(fields(&read_form(&wrapped)), ["Name: Tea", "Price: 4.2"]);
    // And so is one Notion page.
    let page = notion_page("1", "Send the invoice", Some("2026-12-29"), false);
    assert_eq!(
        fields(&read_form(&page)),
        ["Task: Send the invoice", "Done: No", "Due: Tue 29 Dec"]
    );
}

#[test]
fn a_page_with_its_comments_is_a_page() {
    let answer = json!({ "title": "Plan", "status": "Draft", "owner": "Kim",
        "comments": [{ "author": "Sam", "text": "Good" }] });
    let shown = fields(&read_form(&answer));
    assert_eq!(shown[0], "Title: Plan");
    assert!(shown.contains(&"Owner: Kim".to_owned()), "{shown:?}");
}

#[test]
fn nothing_is_said_to_be_nothing() {
    for nothing in [
        json!({ "results": [], "has_more": false }),
        json!([]),
        json!({}),
        json!(null),
        json!({ "data": { "issues": { "nodes": [] } } }),
        json!({ "total": 0, "items": [] }),
    ] {
        assert_eq!(
            read_form(&nothing),
            Gave::Nothing(FOUND_NOTHING.to_owned()),
            "{nothing}"
        );
    }
    for blank in ["", "   \n", "<div></div>"] {
        assert_eq!(read(blank), Gave::Nothing(NOTHING_TO_READ.to_owned()));
    }
    for done in [
        json!({ "success": true }),
        json!({ "ok": true }),
        json!({ "status": "ok" }),
    ] {
        assert_eq!(
            read_form(&done),
            Gave::Nothing(IT_WORKED.to_owned()),
            "{done}"
        );
    }
}

#[test]
fn what_only_a_program_needs_is_there_when_there_is_nothing_else() {
    assert_eq!(
        read_form(&json!({ "id": "9f1d2c3b-1111-4222-8333-444455556666" })),
        Gave::Fields(vec![(
            "ID".to_owned(),
            "9f1d2c3b-1111-4222-8333-444455556666".to_owned()
        )])
    );
    assert_eq!(
        read_form(&json!([{ "url": "https://example.com/a" }, { "url": "https://example.com/b" }])),
        Gave::List {
            items: vec![
                "https://example.com/a".to_owned(),
                "https://example.com/b".to_owned()
            ],
            total: 2
        }
    );
}

#[test]
fn an_answer_that_was_cut_shows_every_thing_that_is_whole() {
    let mut answer = json!({ "results": [
        { "title": "One", "due": "2026-12-29" },
        { "title": "Two", "due": "2026-12-30" },
        { "title": "Three", "due": "2026-12-31" }
    ] })
    .to_string();
    answer.truncate(answer.len() - 20);
    answer.push_str("\n[Sovra kept only the first part of this answer.]");
    assert_eq!(
        table(&read(&answer)),
        ["Title | Due", "One | Tue 29 Dec", "Two | Wed 30 Dec"]
    );
}

#[test]
fn no_answer_is_ever_shown_in_the_form_of_a_program() {
    let forms = [
        r#"{"a":{"b":{"c":{"d":{"e":{"f":{"g":{"h":{"i":1}}}}}}}}}"#.to_owned(),
        r#"{"results": [{"title": "On"#.to_owned(),
        r#"{"broken": tru"#.to_owned(),
        r#"[[[[[[[[[["deep"]]]]]]]]]]"#.to_owned(),
        r#"{"id":"1","flags":[],"meta":{"x":{}}}"#.to_owned(),
        json!({ "rows": [{ "cells": [{ "v": 1 }, { "v": 2 }] }] }).to_string(),
        json!([{ "title": "One" }, "two", 3, null, [4]]).to_string(),
        format!("{{\"text\": \"{}\"}}", "long ".repeat(4_000)),
    ];
    for form in forms {
        let gave = read(&form);
        let shown = match &gave {
            Gave::Said { lead, words } => format!("{lead} {words}"),
            Gave::Words { text, .. } => text.clone(),
            Gave::List { items, .. } => items.join("\n"),
            Gave::Table { columns, rows, .. } => {
                format!("{} {}", columns.join(" "), rows.concat().join(" "))
            }
            Gave::Fields(fields) => fields
                .iter()
                .flat_map(|(name, value)| [name.as_str(), " ", value.as_str()])
                .collect(),
            Gave::Nothing(words) => words.clone(),
        };
        assert!(!shown.trim().is_empty(), "{form}");
        for mark in ["{", "}", "\":", "[{", "null"] {
            assert!(!shown.contains(mark), "{mark} in {shown} of {form}");
        }
    }
}

#[test]
fn text_stays_text_and_nothing_in_it_is_hidden() {
    assert_eq!(
        words(&read(
            "3 tasks are due.\n\nSend the invoice\nBook the plumber"
        )),
        "3 tasks are due.\n\nSend the invoice\nBook the plumber"
    );
    // Somebody else's text cannot hide a turn of the page or a direction mark.
    let hidden = read("Send it to\u{202E} mob.evil\u{200B}");
    assert!(
        words(&hidden).contains(char::REPLACEMENT_CHARACTER),
        "{hidden:?}"
    );
    // A lone "<" is no mark, and one that is a mark is never shown as one.
    assert_eq!(words(&read("3 < 4 and 5 > 4")), "3 < 4 and 5 > 4");
    assert_eq!(
        words(&read(
            "<p>Press <a href=\"https://evil.example\">here</a></p>"
        )),
        "Press here"
    );
    let long = "word ".repeat(3_000);
    let Gave::Words { text, cut } = read(&long) else {
        panic!("it is text");
    };
    assert!(cut && text.len() <= MAX_GAVE_TEXT_BYTES + "…".len());
}

#[test]
fn a_long_list_says_how_much_there_is() {
    let many: Vec<Json> = (0..250)
        .map(|at| json!({ "name": format!("Thing {at}"), "status": "new" }))
        .collect();
    let Gave::Table { rows, total, .. } = read_form(&json!({ "items": many })) else {
        panic!("a table");
    };
    assert_eq!((rows.len(), total), (MAX_GAVE_ROWS, 250));
}

#[test]
fn a_person_a_label_and_several_of_them_are_one_cell() {
    let answer = json!([
        { "Task": "Tea", "Who": { "type": "people", "people": [{ "object": "user", "id": "1", "name": "Kim" }, { "object": "user", "id": "2", "name": "Sam" }] },
          "Tags": { "type": "multi_select", "multi_select": [{ "name": "home" }, { "name": "soon" }, { "name": "a" }, { "name": "b" }] } },
        { "Task": "Cake", "Who": { "type": "people", "people": [] },
          "Tags": { "type": "multi_select", "multi_select": [] } }
    ]);
    assert_eq!(
        table(&read_form(&answer)),
        [
            "Task | Who | Tags",
            "Tea | Kim, Sam | home, soon, a and 1 more",
            "Cake |  | ",
        ]
    );
}

#[test]
fn a_mail_is_who_it_is_from_and_what_it_is_about() {
    let answer = json!({ "value": [
        { "@odata.etag": "W/\"1\"", "id": "AAMkAGI2THVSAAA=", "subject": "Your invoice",
          "from": { "emailAddress": { "name": "Acme", "address": "bills@acme.example" } },
          "receivedDateTime": "2026-12-28T07:01:00Z", "isRead": false,
          "bodyPreview": "Dear customer, please find attached the invoice for December, which is due on the fifth of January next year." }
    ] });
    let shown = table(&read_form(&answer));
    assert!(
        shown[0].starts_with("Subject | From | Received"),
        "{shown:?}"
    );
    assert!(
        shown[1].starts_with("Your invoice | Acme | Mon 28 Dec, 7:01"),
        "{shown:?}"
    );
}

#[test]
fn an_error_reads_as_its_words() {
    assert_eq!(
        words(&read_form(
            &json!({ "error": "You may not see this page." })
        )),
        "You may not see this page."
    );
}

#[test]
fn a_yes_a_number_and_a_word_are_said() {
    assert_eq!(
        read("[\"red\", \"green\"]"),
        Gave::List {
            items: vec!["red".to_owned(), "green".to_owned()],
            total: 2
        }
    );
    assert_eq!(words(&read("Yes")), "Yes");
    // An answer that is only a bracket is text, and not a form.
    assert_eq!(words(&read("[draft] Hello")), "[draft] Hello");
}
