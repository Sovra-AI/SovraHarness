use super::*;

fn source() -> ArtifactSource {
    ArtifactSource {
        session_id: "s".into(),
        message_id: "m".into(),
        author: "Sovra".into(),
        shared_from: String::new(),
        from_group: None,
    }
}

#[test]
fn only_written_kinds_can_be_marked_and_the_mark_starts_off() {
    let trainable: Vec<ArtifactKind> = KINDS
        .iter()
        .map(|info| info.kind)
        .filter(|kind| kind.trainable())
        .collect();
    assert_eq!(
        trainable,
        vec![
            ArtifactKind::Document,
            ArtifactKind::Checklist,
            ArtifactKind::Table,
            ArtifactKind::Code,
            ArtifactKind::Note
        ]
    );
    let draft = ArtifactDraft {
        title: "Letter".into(),
        kind: ArtifactKind::Document,
        language: String::new(),
        content: "Dear Ann".into(),
        source: source(),
    };
    let artifact = Artifact::from_draft("a".into(), draft, Timestamp(1));
    assert!(!artifact.train_ok);
    // Saved before the mark existed: reads back unmarked, and an unmarked one
    // is saved without the field.
    let json = serde_json::to_value(&artifact).unwrap();
    assert!(json.get("train_ok").is_none());
    let read: Artifact = serde_json::from_value(json).unwrap();
    assert!(!read.train_ok);
    let marked = Artifact {
        train_ok: true,
        ..artifact
    };
    let read: Artifact = serde_json::from_value(serde_json::to_value(&marked).unwrap()).unwrap();
    assert!(read.train_ok);
}

#[test]
fn every_kind_has_one_row_in_order() {
    for (index, info) in KINDS.iter().enumerate() {
        assert_eq!(info.kind.info(), &KINDS[index]);
        assert_ne!(info.explanation, "");
    }
    assert_eq!(ArtifactKind::for_language("Mermaid"), ArtifactKind::Diagram);
    assert_eq!(ArtifactKind::for_language("html"), ArtifactKind::Webpage);
    assert_eq!(ArtifactKind::for_language("svg"), ArtifactKind::Picture);
    assert_eq!(ArtifactKind::for_language("python"), ArtifactKind::Code);
    assert_eq!(ArtifactKind::for_language(""), ArtifactKind::Note);
    assert_eq!(file_extension(ArtifactKind::Code, "Python"), "py");
    assert_eq!(file_extension(ArtifactKind::Table, "python"), "csv");
}

#[test]
fn pieces_cover_code_tables_and_checklists() {
    let reply = "Here you go:\n\n```python\nprint('hi')\n```\n\n| Day | Meal |\n|---|---|\n| Mon | Soup |\n\n- [ ] Milk\n- [x] Eggs\n\nDone.";
    let pieces = find_pieces(reply);
    let kinds: Vec<ArtifactKind> = pieces.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [
            ArtifactKind::Code,
            ArtifactKind::Table,
            ArtifactKind::Checklist
        ]
    );
    assert_eq!(pieces[0].content, "print('hi')");
    assert_eq!(pieces[0].language, "python");
    assert_eq!(
        &reply[pieces[1].span.clone()],
        "| Day | Meal |\n|---|---|\n| Mon | Soup |\n"
    );
    assert_eq!(pieces[2].content, "- [ ] Milk\n- [x] Eggs");
}

#[test]
fn saving_a_reply_keeps_the_main_block_or_the_whole_answer() {
    let code = "Shopping script:\n```python\nitems = ['milk', 'eggs', 'bread', 'tea', 'jam']\nfor item in items:\n    print(item)\n```";
    let draft = draft_from_reply(code, source(), "Reply");
    assert_eq!(draft.kind, ArtifactKind::Code);
    assert_eq!(draft.title, "Shopping script");
    assert!(draft.content.starts_with("items"));

    let letter = "# Letter to the council\n\nDear Sir or Madam,\n\nI am writing about the bins.\n\n```text\nRef 123\n```\nYours faithfully";
    let draft = draft_from_reply(letter, source(), "Reply");
    assert_eq!(draft.kind, ArtifactKind::Document);
    assert_eq!(draft.title, "Letter to the council");
    assert_eq!(draft.content, letter);

    let list = "Things for the trip:\n- [ ] Passport\n- [ ] Tickets\nHave fun and remember to rest well on the way there, the journey is long.";
    assert_eq!(
        draft_from_reply(list, source(), "Reply").kind,
        ArtifactKind::Checklist
    );
    let piece = draft_from_piece("mermaid", "graph TD; A-->B\n", source(), "Reply");
    assert_eq!(
        (piece.kind, piece.content.as_str()),
        (ArtifactKind::Diagram, "graph TD; A-->B")
    );
}

#[test]
fn edits_keep_versions_and_titles_stay_clean() {
    let draft = ArtifactDraft {
        title: "## **Plan**\nmore".into(),
        kind: ArtifactKind::Document,
        language: String::new(),
        content: "v1".into(),
        source: source(),
    };
    let mut artifact = Artifact::from_draft(artifact_id(Timestamp(5), 1), draft, Timestamp(5));
    assert_eq!(artifact.id, "art-5-1");
    assert_eq!(artifact.title, "Plan");
    artifact.edit("Plan B", "v2", Timestamp(9));
    artifact.edit("Plan C", "v2", Timestamp(10));
    assert_eq!(artifact.content, "v2");
    assert_eq!(artifact.title, "Plan C");
    assert_eq!(
        artifact.versions.len(),
        1,
        "title-only edits add no version"
    );
    assert_eq!(artifact.versions[0].content, "v1");
    assert_eq!(clean_title("  ", ArtifactKind::Table), "Untitled table");
    artifact.title = "Bills: 2026/27?".into();
    assert_eq!(artifact.file_name(), "Bills 2026 27.md");
}

#[test]
fn tables_export_as_csv_and_parse_from_either_form() {
    let artifact = Artifact::from_draft(
        "a".into(),
        ArtifactDraft {
            title: "Meals".into(),
            kind: ArtifactKind::Table,
            language: String::new(),
            content: "| Day | Meal |\n|---|---|\n| Mon | Soup, bread |".into(),
            source: source(),
        },
        Timestamp(1),
    );
    assert_eq!(artifact.export_text(), "Day,Meal\nMon,\"Soup, bread\"\n");
    let (headers, rows) = parse_markdown_table("a,b\n1,2").expect("csv");
    assert_eq!((headers.len(), rows.len()), (2, 1));
    assert!(parse_markdown_table("just words").is_none());
    assert_eq!(artifact.preview(), "Day | Meal");
}

/// Regression: a table already written as CSV was re-read by splitting on
/// commas, so `"Smith, John"` became two cells in the saved file.
#[test]
fn a_csv_table_is_saved_as_written_and_an_escaped_pipe_stays_in_its_cell() {
    let table = |content: &str| {
        Artifact::from_draft(
            "a".into(),
            ArtifactDraft {
                title: "People".into(),
                kind: ArtifactKind::Table,
                language: String::new(),
                content: content.into(),
                source: source(),
            },
            Timestamp(1),
        )
    };
    let csv = "Name,Age\n\"Smith, John\",42\n\"Said \"\"hi\"\"\",7\n";
    assert_eq!(table(csv).export_text(), csv);
    let prose = "First, do this.\nThen, do that.\n";
    assert_eq!(table(prose).export_text(), prose);
    let piped = "| Rule | Means |\n|---|---|\n| a \\| b | either |\n";
    assert_eq!(table(piped).export_text(), "Rule,Means\na | b,either\n");
    let (headers, rows) = parse_markdown_table(piped).expect("markdown");
    assert_eq!(headers, ["Rule", "Means"]);
    assert_eq!(rows, [["a | b", "either"]]);
    let (headers, rows) = parse_markdown_table("Day | Meal\n--- | ---\nMon | Soup").expect("bare");
    assert_eq!(headers, ["Day", "Meal"]);
    assert_eq!(rows, [["Mon", "Soup"]]);
}

#[test]
fn code_cards_show_short_source_lines() {
    let html = "<!DOCTYPE html> <html lang=\"en\"> <head> <meta charset=\"UTF-8\"> <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"> <title>Cyber Council</title></head></html>";
    let lines = source_card_lines(html);
    assert_eq!(lines.first().map(String::as_str), Some("<!DOCTYPE html>"));
    assert_eq!(lines.get(1).map(String::as_str), Some("<html lang=\"en\">"));
    assert!(
        lines
            .iter()
            .any(|line| line.contains("<title>Cyber Council</title>")),
        "the page title should stay whole: {lines:?}"
    );
    assert!(
        lines.len() > 1 && lines.len() <= 6,
        "a packed page should become a few lines: {lines:?}"
    );
    assert!(
        lines.iter().all(|line| line.chars().count() <= 72),
        "a card line ran on: {lines:?}"
    );
    assert!(
        lines.iter().all(|line| !line.contains("><")),
        "tags were left smashed together: {lines:?}"
    );

    let code = "fn main() {\n    println!(\"hi\");\n}\n";
    assert_eq!(
        source_card_lines(code),
        ["fn main() {", "    println!(\"hi\");", "}"]
    );

    let packed =
        "const label = \"Cyber Council website banner for the front page of the village hall\";";
    let wrapped = source_card_lines(packed);
    assert!(
        wrapped.len() > 1,
        "one long code line should break: {wrapped:?}"
    );
    assert!(wrapped.iter().all(|line| line.chars().count() <= 72));
    assert!(wrapped[0].starts_with("const label"));

    assert!(ArtifactKind::Webpage.previews_as_source());
    assert!(ArtifactKind::Code.previews_as_source());
    assert!(!ArtifactKind::Note.previews_as_source());
    assert!(!ArtifactKind::Screen.previews_as_source());
    assert!(!ArtifactKind::Table.previews_as_source());
    assert_eq!(source_card_lines("HashMap<String, Vec<u8>>").len(), 1);
}

#[test]
fn library_folds_events_filters_and_counts() {
    let make = |id: &str, kind, at| {
        Artifact::from_draft(
            id.into(),
            ArtifactDraft {
                title: id.into(),
                kind,
                language: String::new(),
                content: format!("content of {id}"),
                source: source(),
            },
            Timestamp(at),
        )
    };
    let mut library = ArtifactLibrary::default();
    library.apply(&ArtifactEvent::Loaded(vec![
        make("old", ArtifactKind::Code, 1),
        make("new", ArtifactKind::Document, 2),
    ]));
    assert_eq!(library.artifacts[0].id, "new");
    library.apply(&ArtifactEvent::Saved(Box::new(make(
        "newest",
        ArtifactKind::Code,
        3,
    ))));
    assert_eq!(library.artifacts[0].id, "newest");
    assert_eq!(
        library.notice.as_deref(),
        Some("Saved “newest” to Artifacts")
    );
    let code = ArtifactFilter {
        kind: Some(ArtifactKind::Code),
        query: String::new(),
        ..Default::default()
    };
    assert_eq!(library.filtered(&code).len(), 2);
    let search = ArtifactFilter {
        kind: None,
        query: "OF OLD".into(),
        ..Default::default()
    };
    assert_eq!(library.filtered(&search).len(), 1);
    assert_eq!(
        library.kind_counts(),
        [(ArtifactKind::Document, 1), (ArtifactKind::Code, 2)]
    );
    library.apply(&ArtifactEvent::Deleted { id: "old".into() });
    assert!(library.get("old").is_none());
}

#[test]
fn browser_pages_escape_text_and_keep_html() {
    let mut artifact = Artifact::from_draft(
        "a".into(),
        ArtifactDraft {
            title: "<Flow>".into(),
            kind: ArtifactKind::Diagram,
            language: "mermaid".into(),
            content: "graph TD; A-->B".into(),
            source: source(),
        },
        Timestamp(1),
    );
    let page = browser_page(&artifact);
    assert!(page.contains("&lt;Flow&gt;"));
    assert!(page.contains("A--&gt;B"));
    assert!(page.contains("mermaid"));
    artifact.kind = ArtifactKind::Webpage;
    artifact.content = "<h1>Hi</h1>".into();
    assert_eq!(browser_page(&artifact), "<h1>Hi</h1>");
}

#[test]
fn deployment_addresses_are_ephemeral_and_removed_on_stop_or_delete() {
    let mut library = ArtifactLibrary::default();
    library.apply(&ArtifactEvent::Deployed {
        id: "site".into(),
        url: "http://127.0.0.1:1234/".into(),
    });
    assert_eq!(
        library.deployments.get("site").map(String::as_str),
        Some("http://127.0.0.1:1234/")
    );
    library.apply(&ArtifactEvent::DeploymentStopped { id: "site".into() });
    assert!(library.deployments.is_empty());
    library.apply(&ArtifactEvent::Deployed {
        id: "site".into(),
        url: "http://127.0.0.1:1235/".into(),
    });
    library.apply(&ArtifactEvent::Deleted { id: "site".into() });
    assert!(library.deployments.is_empty());
}

#[test]
fn folders_favorites_and_sorting_work_with_old_saved_artifacts() {
    let mut first = Artifact::from_draft(
        "a".into(),
        ArtifactDraft {
            title: "Zebra".into(),
            kind: ArtifactKind::Note,
            language: String::new(),
            content: "notes".into(),
            source: source(),
        },
        Timestamp(1),
    );
    first.collection = "Garden".into();
    first.pinned = true;
    let second = Artifact::from_draft(
        "b".into(),
        ArtifactDraft {
            title: "Apple".into(),
            kind: ArtifactKind::Note,
            language: String::new(),
            content: "notes".into(),
            source: source(),
        },
        Timestamp(2),
    );
    let mut legacy = serde_json::to_value(&second).unwrap();
    legacy.as_object_mut().unwrap().remove("collection");
    legacy.as_object_mut().unwrap().remove("pinned");
    assert_eq!(serde_json::from_value::<Artifact>(legacy).unwrap(), second);
    let mut library = ArtifactLibrary::default();
    library.apply(&ArtifactEvent::Loaded(vec![first, second]));
    assert_eq!(library.collections().get("Garden"), Some(&1));
    let filter = ArtifactFilter {
        collection: Some("Garden".into()),
        favorites_only: true,
        ..Default::default()
    };
    assert_eq!(library.filtered(&filter)[0].id, "a");
    let filter = ArtifactFilter {
        sort: ArtifactSort::Name,
        ..Default::default()
    };
    assert_eq!(
        library
            .filtered(&filter)
            .iter()
            .map(|a| a.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "a"]
    );
    let filter = ArtifactFilter {
        sort: ArtifactSort::Oldest,
        ..Default::default()
    };
    assert_eq!(library.filtered(&filter)[0].id, "a");
}
