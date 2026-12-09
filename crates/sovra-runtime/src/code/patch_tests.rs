//! The `patch` tool against in-memory project files: one card for every file,
//! nothing written before approval, and all or nothing after it.

use super::*;

fn patch(text: &str) -> CodeToolRequest {
    CodeToolRequest::Patch {
        hunks: sovra_core::code::patch::parse(text).expect("a valid patch"),
    }
}

const FOUR_FILES: &str = "*** Begin Patch
*** Add File: README.md
+# App
*** Update File: src/lib.rs
*** Move to: src/math.rs
@@ pub fn add() -> i32 {
-    1
+    2
*** Add File: old.txt
+going
*** Delete File: old.txt
*** Update File: notes.txt
-a
+b
*** End Patch";

fn seeded(mode: PermissionMode) -> (Arc<Access>, Arc<Memory>, async_channel::Receiver<Event>) {
    let (access, memory, events) = setup(mode);
    memory.seed("notes.txt", "a\n");
    memory.seed("old.txt", "kept until now\n");
    (access, memory, events)
}

#[tokio::test]
async fn one_card_shows_every_file_and_nothing_is_written_before_approval() {
    let (access, memory, events) = seeded(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current()
            .spawn(async move { access.call("call_0", patch(FOUR_FILES)).await })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking);
    assert_eq!(asking.summary, "Patch 5 files");
    let paths: Vec<&str> = asking
        .changes()
        .map(|change| change.path.as_str())
        .collect();
    // Net changes in first-touch order: the add-then-delete of old.txt is a delete.
    assert_eq!(
        paths,
        [
            "README.md",
            "src/lib.rs",
            "src/math.rs",
            "old.txt",
            "notes.txt"
        ]
    );
    assert_eq!(
        memory.get("src/lib.rs").as_deref(),
        Some("pub fn add() -> i32 {\n    1\n}\n")
    );
    assert_eq!(memory.get("README.md"), None);

    assert!(
        access
            .shared
            .answer(&asking.call_id, CodeAnswer::Allow)
            .is_some()
    );
    let CodeToolOutcome::Done(report) = running.await.expect("tool call") else {
        panic!("the patch applies");
    };
    assert_eq!(
        report,
        "Success. Updated the following files:\nA README.md\nD src/lib.rs\nA src/math.rs\nD old.txt\nM notes.txt"
    );
    assert_eq!(memory.get("README.md").as_deref(), Some("# App\n"));
    assert_eq!(memory.get("src/lib.rs"), None);
    assert_eq!(
        memory.get("src/math.rs").as_deref(),
        Some("pub fn add() -> i32 {\n    2\n}\n")
    );
    assert_eq!(memory.get("old.txt"), None);
    assert_eq!(memory.get("notes.txt").as_deref(), Some("b\n"));

    // Undo puts every file back.
    assert!(access.shared.undoable());
    let turn = *access
        .shared
        .turn
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let plan = access
        .shared
        .checkpoints
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .rewind_to(turn);
    for (path, before) in &plan {
        memory.restore("", path, before).expect("restore");
    }
    assert_eq!(memory.get("README.md"), None);
    assert_eq!(memory.get("src/math.rs"), None);
    assert_eq!(memory.get("old.txt").as_deref(), Some("kept until now\n"));
    assert_eq!(memory.get("notes.txt").as_deref(), Some("a\n"));
    assert!(
        memory
            .get("src/lib.rs")
            .expect("restored")
            .contains("    1")
    );
}

#[tokio::test]
async fn a_patch_that_does_not_fit_fails_before_asking() {
    let (access, memory, events) = seeded(PermissionMode::Manual);
    let outcome = access
        .call(
            "call_0",
            patch("*** Begin Patch\n*** Add File: new.txt\n+x\n*** Update File: notes.txt\n-nope\n+b\n*** End Patch"),
        )
        .await;
    let CodeToolOutcome::Failed(message) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(
        message
            .starts_with("patch verification failed: Failed to find expected lines in notes.txt"),
        "{message}"
    );
    assert_eq!(next_call(&events).await.state, CallState::Failed);
    assert_eq!(memory.get("new.txt"), None, "nothing is written");
    let missing = access
        .call(
            "call_1",
            patch("*** Begin Patch\n*** Delete File: gone.txt\n*** End Patch"),
        )
        .await;
    assert!(
        matches!(&missing, CodeToolOutcome::Failed(message) if message.contains("Failed to delete gone.txt: file does not exist")),
        "{missing:?}"
    );
}

#[tokio::test]
async fn a_file_changed_during_approval_puts_back_everything_already_written() {
    let (access, memory, events) = seeded(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move {
            access
                .call(
                    "call_0",
                    patch("*** Begin Patch\n*** Add File: README.md\n+# App\n*** Update File: notes.txt\n-a\n+b\n*** End Patch"),
                )
                .await
        })
    };
    let asking = next_call(&events).await;
    // Someone edits notes.txt while the card is open.
    memory.seed("notes.txt", "edited by hand\n");
    assert!(
        access
            .shared
            .answer(&asking.call_id, CodeAnswer::Allow)
            .is_some()
    );
    let outcome = running.await.expect("tool call");
    assert!(
        matches!(&outcome, CodeToolOutcome::Failed(message) if message.ends_with("Nothing was changed.")),
        "{outcome:?}"
    );
    assert_eq!(memory.get("README.md"), None, "the first file was put back");
    assert_eq!(memory.get("notes.txt").as_deref(), Some("edited by hand\n"));
}

#[tokio::test]
async fn plan_mode_refuses_a_patch_and_an_unchanged_one_is_a_no_op() {
    let (access, memory, _) = seeded(PermissionMode::Plan);
    let outcome = access.call("call_0", patch(FOUR_FILES)).await;
    assert!(
        matches!(outcome, CodeToolOutcome::Refused(_)),
        "{outcome:?}"
    );
    assert_eq!(memory.get("README.md"), None);

    let (access, _, _) = seeded(PermissionMode::AcceptEdits);
    let outcome = access
        .call(
            "call_1",
            patch("*** Begin Patch\n*** Update File: notes.txt\n-a\n+a\n*** End Patch"),
        )
        .await;
    assert_eq!(
        outcome,
        CodeToolOutcome::Done("No change: the files already have this content.".into())
    );
}
