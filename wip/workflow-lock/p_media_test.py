import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
sub('crates/sovra-runtime/src/chat_media.rs',[
('''    #[tokio::test]
    async fn data_query_media_streams_all_four_sources_and_enforces_security() {
''','''    /// The file a workflow is saved in means nothing to a person, and names things no
    /// screen shows. Whoever lists, opens, shows or streams it is given its steps.
    #[tokio::test]
    async fn a_workflow_is_shown_as_its_steps_and_never_as_the_file_it_is_saved_in() {
        use sovra_core::workflows::{
            ActionName, Definition, DoStep, EditorOnly, Input, Limits, SCHEMA_VERSION, Step,
            StepId, Value, When, WorkflowId,
        };
        let definition = Definition {
            schema_version: SCHEMA_VERSION,
            id: WorkflowId::from("wf-1"),
            title: "Morning note".into(),
            description: String::new(),
            when: When::ByHand,
            steps: vec![Step::Do(DoStep {
                id: StepId::from("say-hello"),
                action: ActionName::from("chat.say"),
                connection: None,
                inputs: [("text".to_owned(), Input::Value(Value::text("Good morning")))].into(),
            })],
            limits: Limits::starter(),
            editor: EditorOnly::default(),
        };
        let saved = serde_json::to_string(&definition).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let workflow = Artifact::from_draft(
            "wf-1".into(),
            ArtifactDraft {
                title: "Morning note".into(),
                kind: ArtifactKind::Workflow,
                language: String::new(),
                content: saved,
                source: ArtifactSource {
                    session_id: "chat-1".into(),
                    ..Default::default()
                },
            },
            Timestamp(50),
        );
        let memory: Arc<dyn MemoryStore> = Arc::new(TestMemory {
            threads: Mutex::default(),
            artifacts: Mutex::new(vec![workflow]),
        });
        let (ev_tx, _ev_rx) = async_channel::unbounded();
        let artifacts = ArtifactRuntime::new(Some(memory.clone()), ev_tx, tmp.path().into(), None);
        let provider = RuntimeChatMediaProvider {
            meetings: None,
            artifacts: Some(artifacts.clone()),
            memory: Some(memory.clone()),
            files: None,
            live_attachments: LiveChatAttachments::default(),
            playback: None,
        };
        let is_for_a_person = |shown: &str| {
            assert!(shown.contains("Good morning"), "{shown}");
            for inside in ["schema_version", "say-hello", "chat.say", "{"] {
                assert!(!shown.contains(inside), "{inside}: {shown}");
            }
        };

        let listed = provider.list_viewable("chat-1", None, None).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].mime_type, "text/markdown");
        assert!(listed[0].file_name.ends_with(".md"), "{:?}", listed[0]);

        let item = provider
            .resolve_for_chat("chat-1", "artifact", "wf-1", None)
            .await
            .unwrap();
        assert_eq!(item.mime_type, "text/markdown");
        assert_eq!(item.file_name, listed[0].file_name);
        is_for_a_person(item.preview_text.as_deref().unwrap());
        // What a chat hands in with it is not taken over.
        let claimed = ChatMediaItem {
            preview_text: Some("{\\"schema_version\\":1}".into()),
            ..item
        };
        let shown = validate_present_in_chat(
            "chat-1",
            &claimed,
            None,
            Some(&artifacts),
            Some(&memory),
            None,
            None,
        )
        .await
        .unwrap();
        is_for_a_person(shown.preview_text.as_deref().unwrap());

        let streamed = crate::remote_control::answer_media_query(
            "artifact",
            Some("chat-1"),
            "wf-1",
            None,
            0,
            false,
            None,
            Some(&artifacts),
            Some(&memory),
            None,
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(streamed["mime"], "text/markdown");
        let data = base64::engine::general_purpose::STANDARD
            .decode(streamed["data"].as_str().unwrap())
            .unwrap();
        is_for_a_person(std::str::from_utf8(&data).unwrap());
    }

    #[tokio::test]
    async fn data_query_media_streams_all_four_sources_and_enforces_security() {
'''),
])
