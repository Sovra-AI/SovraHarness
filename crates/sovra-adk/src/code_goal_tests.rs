use super::*;
use sovra_core::code::goal::GoalVerdict;

fn helper(steps: Vec<Step>) -> (Arc<ScriptLlm>, Arc<FakeAccess>, crate::CodeHelper) {
    let llm = Arc::new(ScriptLlm {
        steps,
        requests: Mutex::new(Vec::new()),
    });
    let harness =
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm.clone(), vec![]).unwrap();
    let access = Arc::new(FakeAccess::default());
    let helper = harness.code_helper("goal-session", access.clone());
    (llm, access, helper)
}

#[tokio::test]
async fn reviewer_reads_evidence_without_tools_and_does_not_pollute_worker_history() {
    let (llm, access, helper) = helper(vec![
        Step::Call("read_file", json!({"path":"src/lib.rs"})),
        Step::Say("The function is present."),
        Step::Say(r#"{"verdict":"done","reason":"review-only-marker"}"#),
        Step::Say("Ready for the next request."),
    ]);
    let (tx, _rx) = async_channel::unbounded();
    let mut request = turn("Read the file", PermissionMode::Plan);
    request.goal = Some("Find the add function".into());
    helper.run_turn(&request, &tx).await.unwrap();
    assert!(helper.goal_used_tools());
    assert!(matches!(
        helper
            .review_goal("Find the add function", &[], &[])
            .await
            .unwrap(),
        GoalVerdict::Done { .. }
    ));
    assert_eq!(access.calls.lock().unwrap().len(), 1);
    helper
        .run_turn(&turn("What next?", PermissionMode::Plan), &tx)
        .await
        .unwrap();
    assert!(!helper.goal_used_tools());
    let requests = llm.requests.lock().unwrap();
    assert!(requests[0].contains("A coding goal remains active"));
    assert!(requests[2].contains("tool_result"));
    assert!(requests[2].contains("pub fn add() {}"));
    assert!(requests[2].contains("tools=[]"));
    assert!(!requests[3].contains("review-only-marker"));
    assert!(!requests[3].contains("independent reviewer"));
    assert!(requests[3].contains("Read the file"));
}

#[tokio::test]
async fn malformed_reviews_get_exactly_one_retry() {
    let (llm, _, helper) = helper(vec![
        Step::Say("Working"),
        Step::Say("Probably done"),
        Step::Say("Still not JSON"),
    ]);
    let (tx, _rx) = async_channel::unbounded();
    helper
        .run_turn(&turn("Fix it", PermissionMode::Manual), &tx)
        .await
        .unwrap();
    assert!(
        helper
            .review_goal("Fix it", &[], &[])
            .await
            .unwrap_err()
            .contains("two attempts")
    );
    assert_eq!(llm.requests.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn a_review_cannot_call_the_workers_tools() {
    let (_, access, helper) = helper(vec![
        Step::Say("Working"),
        Step::Call("read_file", json!({"path":"secret.txt"})),
    ]);
    let (tx, _rx) = async_channel::unbounded();
    helper
        .run_turn(&turn("Fix it", PermissionMode::Manual), &tx)
        .await
        .unwrap();
    assert!(helper.review_goal("Fix it", &[], &[]).await.is_err());
    assert!(access.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_wait_verdict_uses_actual_running_work_and_finished_output() {
    let (llm, _, helper) = helper(vec![
        Step::Say("Tests started"),
        Step::Say(r#"{"verdict":"wait","reason":"cargo test is running"}"#),
    ]);
    let (tx, _rx) = async_channel::unbounded();
    helper
        .run_turn(&turn("Run the tests", PermissionMode::Manual), &tx)
        .await
        .unwrap();
    let verdict = helper
        .review_goal(
            "All tests pass",
            &["job-1: cargo test".into()],
            &["Earlier lint passed".into()],
        )
        .await
        .unwrap();
    assert!(matches!(verdict, GoalVerdict::Wait { .. }));
    let requests = llm.requests.lock().unwrap();
    assert!(requests[1].contains("job-1: cargo test"));
    assert!(requests[1].contains("Earlier lint passed"));
}

#[tokio::test]
async fn reviewer_compacts_once_on_overflow_and_goal_remains_in_the_next_turn() {
    let (llm, _, helper) = helper(vec![
        Step::Say("Working"),
        Step::Fail("context_length_exceeded"),
        Step::Say("## Objective\nFix the parser\n## Next Move\nRun the tests"),
        Step::Say(r#"{"verdict":"continue","reason":"Tests missing","next_step":"Run tests"}"#),
        Step::Say("Tests passed"),
    ]);
    let (tx, _rx) = async_channel::unbounded();
    let mut request = turn("Fix the parser", PermissionMode::Plan);
    request.goal = Some("Fix the parser and test it".into());
    helper.run_turn(&request, &tx).await.unwrap();
    assert!(matches!(
        helper
            .review_goal("Fix the parser and test it", &[], &[])
            .await
            .unwrap(),
        GoalVerdict::Continue { .. }
    ));
    assert!(helper.take_compacted_notice());
    helper.run_turn(&request, &tx).await.unwrap();
    let requests = llm.requests.lock().unwrap();
    assert!(requests[3].contains("Fix the parser"));
    assert_eq!(
        requests[4].matches("A coding goal remains active").count(),
        1
    );
}

#[tokio::test]
async fn repeated_review_overflow_stops_after_one_compaction() {
    let (llm, _, helper) = helper(vec![
        Step::Say("Working"),
        Step::Fail("context_length_exceeded"),
        Step::Say("## Objective\nFix it"),
        Step::Fail("context_length_exceeded"),
    ]);
    let (tx, _rx) = async_channel::unbounded();
    helper
        .run_turn(&turn("Fix it", PermissionMode::Plan), &tx)
        .await
        .unwrap();
    assert!(
        helper
            .review_goal("Fix it", &[], &[])
            .await
            .unwrap_err()
            .contains("after summarising")
    );
    assert_eq!(llm.requests.lock().unwrap().len(), 4);
}
