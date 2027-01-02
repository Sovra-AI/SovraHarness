//! What is remembered of a scheduled task that the AI wrote in a chat for a group, with
//! the store Sovra ships.

use super::*;
use sovra_core::ScheduleCommand;
use sovra_core::ScheduleStore;
use sovra_core::chat_group::{FromGroup, SeenBy};
use sovra_core::group::GroupId;

/// The task is marked with its group and has run once by itself. An ordinary chat then
/// asks about the same thing.
#[test]
fn a_task_from_a_group_is_not_recalled_by_another_chat() {
    const WORDS: &str = "zebra lantern";
    const QUESTION: &str = "When is the boiler serviced?";
    let fixture = Fixture::new();
    std::fs::create_dir_all(&fixture.root).unwrap();
    let store = Arc::new(sovra_runtime::JsonScheduleStore::new(
        fixture.root.join("schedules.json"),
    ));
    let mut book = sovra_core::ScheduleBook::default();
    let made = sovra_core::create_in_book(
        &mut book,
        "Boiler",
        "every day at 9",
        &format!("Say that the boiler is serviced in March by {WORDS}"),
        None,
        sovra_core::Timestamp(1),
        &sovra_core::LocalZone::utc(),
    )
    .unwrap();
    book.schedules[0].from_group = Some(FromGroup {
        group: GroupId([7; 32]),
        seen_by: SeenBy::Everyone,
    });
    // Not due by itself: the test starts it.
    book.schedules[0].next_run_at = sovra_core::Timestamp(i64::MAX / 2);
    store.save(&book).unwrap();

    let mut driver = fixture.start_with(None, Some(store));
    driver.prompt("before", QUESTION, ConversationContext::default());
    let sent = fixture.request_for(QUESTION).body.to_string();
    assert!(!sent.contains(WORDS), "nothing is known yet: {sent}");

    driver.send(Command::Schedule(ScheduleCommand::RunNow {
        id: made.id,
        session_id: None,
    }));
    driver.wait(|event| {
        matches!(event, Event::AgentCompleted { session_id } if session_id.starts_with("sched-"))
    });
    driver.prompt(
        "another",
        "Tell me when the boiler is serviced",
        ConversationContext::default(),
    );
    let sent = fixture
        .request_for("Tell me when the boiler is serviced")
        .body
        .to_string();
    assert!(
        !sent.contains(WORDS),
        "an ordinary chat was sent the group's words: {sent}"
    );
    driver.close();
}
