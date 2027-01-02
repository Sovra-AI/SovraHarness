use super::*;

#[test]
fn scopes_follow_mode_read_only_and_drive_flags() {
    let mut s = NotebookLmSettings::default();
    assert_eq!(
        scopes_for(&s),
        vec!["openid", "email", "profile", PERSONAL_SCOPE_RW]
    );
    s.read_only = true;
    assert_eq!(
        scopes_for(&s),
        vec!["openid", "email", "profile", PERSONAL_SCOPE_RO]
    );
    s.mode = NotebookLmMode::Enterprise;
    s.read_only = false;
    assert_eq!(
        scopes_for(&s),
        vec!["openid", "email", "profile", ENTERPRISE_SCOPE]
    );
    s.include_drive = true;
    assert_eq!(
        scopes_for(&s),
        vec![
            "openid",
            "email",
            "profile",
            ENTERPRISE_SCOPE,
            DRIVE_READONLY_SCOPE
        ]
    );
}

#[test]
fn location_hosts_use_official_rep_multi_region_endpoints() {
    assert_eq!(
        NotebookLmLocation::Global.api_base(),
        "https://discoveryengine.googleapis.com/v1alpha"
    );
    assert_eq!(
        NotebookLmLocation::Us.api_base(),
        "https://discoveryengine.us.rep.googleapis.com/v1alpha"
    );
    assert_eq!(
        NotebookLmLocation::Eu.api_base(),
        "https://discoveryengine.eu.rep.googleapis.com/v1alpha"
    );
    assert_eq!(
        NotebookLmLocation::Us.upload_base(),
        "https://discoveryengine.us.rep.googleapis.com/upload/v1alpha"
    );
    assert_eq!(
        NotebookLmLocation::Eu.upload_base(),
        "https://discoveryengine.eu.rep.googleapis.com/upload/v1alpha"
    );
}

#[test]
fn validates_project_ids_urls_mime_types_and_mode_support() {
    assert!(validate_project_id("my-project-123").is_ok());
    assert!(validate_project_id("123456789012").is_ok());
    assert!(validate_project_id("-bad").is_err());
    assert!(validate_project_id("bad/id").is_err());
    assert!(validate_project_id("ab").is_err());

    assert!(validate_safe_id("nb_123.abc-9", "notebook ID").is_ok());
    assert!(validate_safe_id("../other", "notebook ID").is_err());
    assert!(validate_safe_id("a/b", "notebook ID").is_err());

    assert!(validate_https_url("https://example.com/article", NotebookLmMode::Personal).is_ok());
    assert!(validate_https_url("http://example.com", NotebookLmMode::Personal).is_err());
    assert!(
        validate_https_url(
            "https://drive.google.com/file/d/123",
            NotebookLmMode::Personal
        )
        .is_err()
    );
    assert!(
        validate_https_url(
            "https://drive.google.com/file/d/123",
            NotebookLmMode::Enterprise
        )
        .is_ok()
    );
    assert!(validate_youtube_url("https://youtu.be/abc123").is_ok());
    assert!(validate_youtube_url("https://example.com/watch?v=1").is_err());

    assert!(is_supported_upload_mime("application/pdf"));
    assert!(is_supported_upload_mime("audio/mpeg"));
    assert!(is_supported_upload_mime("image/webp"));
    assert!(is_supported_upload_mime("text/markdown; charset=utf-8"));
    assert!(!is_supported_upload_mime("application/x-msdownload"));

    let delete = NotebookLmRequest::BatchDeleteNotebooks {
        notebook_ids: vec!["nb1".into()],
    };
    assert!(delete.validate(NotebookLmMode::Personal).is_err());
    assert!(delete.validate(NotebookLmMode::Enterprise).is_ok());
    assert!(approval_for(7, &delete).is_some());

    let rename = NotebookLmRequest::RenameNotebook {
        notebook_id: "nb1".into(),
        title: "Renamed".into(),
    };
    assert!(rename.validate(NotebookLmMode::Personal).is_ok());
    assert!(rename.validate(NotebookLmMode::Enterprise).is_err());
    assert!(approval_for(8, &rename).is_none());

    let share = NotebookLmRequest::ShareNotebook {
        notebook_id: "nb1".into(),
        entries: vec![ShareEntry {
            email: "colleague@example.com".into(),
            role: ProjectRole::Writer,
        }],
        notify_via_email: false,
    };
    assert!(share.validate(NotebookLmMode::Enterprise).is_ok());
    let card = approval_for(9, &share).expect("share asks first");
    assert!(
        card.details
            .iter()
            .any(|line| line.contains("colleague@example.com"))
    );

    let interact = NotebookLmRequest::InteractSources {
        notebook_id: "nb1".into(),
        user_query: "Summarize key dates".into(),
    };
    assert!(interact.validate(NotebookLmMode::Personal).is_err());
    assert!(interact.validate(NotebookLmMode::Enterprise).is_ok());
    assert!(interact.is_read_only());

    let upload = NotebookLmRequest::UploadFileSource {
        notebook_id: "nb1".into(),
        display_name: "notes.pdf".into(),
        mime_type: "application/pdf".into(),
        local_path: "/tmp/notes.pdf".into(),
    };
    let upload_card = approval_for(10, &upload).expect("file uploads ask first");
    assert!(
        upload_card
            .details
            .iter()
            .any(|line| line.contains("/tmp/notes.pdf"))
    );
}

#[test]
fn connection_clears_pending_approvals_on_disconnect() {
    let mut conn = NotebookLmConnection::default();
    let acc = NotebookLmAccount {
        email: "sam@example.com".into(),
        name: "Sam".into(),
        mode: NotebookLmMode::Enterprise,
        project_id: "123456".into(),
        ..Default::default()
    };
    conn.apply(&NotebookLmEvent::Changed(NotebookLmState::Connected(acc)));
    let card = approval_for(
        1,
        &NotebookLmRequest::DeleteAudioOverview {
            notebook_id: "nb1".into(),
            audio_overview_id: "ao1".into(),
        },
    )
    .unwrap();
    conn.apply(&NotebookLmEvent::ApprovalAsked(card));
    assert_eq!(conn.asking.len(), 1);
    conn.apply(&NotebookLmEvent::Changed(NotebookLmState::NotConnected));
    assert_eq!(conn.asking, Vec::<NotebookLmApproval>::new());
}

#[test]
fn extracts_project_number_from_google_client_id() {
    assert_eq!(
        project_number_from_client_id("347748509638-abc123.apps.googleusercontent.com").as_deref(),
        Some("347748509638")
    );
    assert_eq!(
        project_number_from_client_id("  123456-xyz.apps.googleusercontent.com  ").as_deref(),
        Some("123456")
    );
    assert_eq!(project_number_from_client_id("not-a-google-id"), None);
    assert_eq!(
        project_number_from_client_id("abc-xyz.apps.googleusercontent.com"),
        None
    );
    assert_eq!(
        project_number_from_client_id("12-xyz.apps.googleusercontent.com"),
        None
    );
}
