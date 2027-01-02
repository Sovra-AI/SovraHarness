//! What a phone sees must be what is saved, and a look must cost what changed.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sovra_core::remote_control::MAX_PAGE;
use sovra_core::remote_control::data::{chat_list, chats};
use sovra_core::{
    ChatMessage, ChatSummary, ChatThread, ConversationKind, MemoryStore, NEW_CHAT_TITLE, Timestamp,
};

use crate::{StoreConfig, SurrealStore};

thread_local! {
    /// How often the messages of a chat were read and parsed. A test runs in one thread.
    pub(crate) static CHATS_READ: Cell<usize> = const { Cell::new(0) };
}

/// How many chats were read since the last time this was asked.
fn read() -> usize {
    CHATS_READ.replace(0)
}

async fn empty() -> SurrealStore {
    SurrealStore::open(StoreConfig::in_memory()).await.unwrap()
}

fn chat(id: &str, updated: i64, messages: usize) -> ChatThread {
    let mut chat = ChatThread::new(id, Timestamp(updated));
    chat.title = format!("About {id}");
    for index in 0..messages {
        let text = format!("line {index} of {id}");
        chat.messages
            .push(ChatMessage::user(format!("{id}-{index}"), text, "10:00"));
    }
    chat
}

/// A store with so many chats, the last one the newest.
async fn with_chats(count: usize) -> SurrealStore {
    let store = empty().await;
    for index in 0..count {
        let updated = i64::try_from(index).unwrap();
        let chat = chat(&format!("c{index}"), updated, 3);
        store.save_chat_thread(&chat).await.unwrap();
    }
    read();
    store
}

/// What a phone is told, from the summaries and from whole chats.
async fn both_ways(store: &SurrealStore, limit: usize) -> [String; 2] {
    let summaries = store.chat_summaries(limit).await.unwrap();
    let whole = store.list_chat_threads(limit).await.unwrap();
    assert_eq!(
        summaries.to_vec(),
        whole.iter().map(ChatSummary::of).collect::<Vec<_>>()
    );
    [
        chat_list(&summaries, Some(10), Some("open")).to_string(),
        chats(&whole, Some(10), Some("open")).to_string(),
    ]
}

/// How many chats ten looks at the list read, of which the newest says so much.
async fn ten_looks(store: &SurrealStore, newest: (&str, usize)) -> usize {
    for _ in 0..10 {
        let list = store.chat_summaries(MAX_PAGE).await.unwrap();
        assert_eq!(list.len(), MAX_PAGE);
        assert_eq!((list[0].id.as_str(), list[0].messages), newest);
    }
    read()
}

#[tokio::test]
async fn a_look_at_the_list_reads_only_the_chats_written_since_the_last_one() {
    // Ten more than are listed: c0 to c9 are not.
    let store = with_chats(MAX_PAGE + 10).await;
    let mut counts = vec![ten_looks(&store, ("c209", 3)).await];
    counts.push(ten_looks(&store, ("c209", 3)).await);
    // A reply is being written in the newest chat, then in an older one, then in one that
    // was not listed. Then there is a new one.
    for (id, updated) in [("c209", 301), ("c50", 302), ("c3", 303), ("new", 304)] {
        store.save_chat_thread(&chat(id, updated, 5)).await.unwrap();
        counts.push(ten_looks(&store, (id, 5)).await);
    }
    // One goes, and another is listed in its place.
    let gone = store.delete_chat_thread("c60", Timestamp(305)).await;
    gone.unwrap();
    counts.push(ten_looks(&store, ("new", 5)).await);
    assert_eq!(counts, [MAX_PAGE, 0, 1, 1, 1, 1, 1]);
}

#[tokio::test]
async fn a_look_at_the_open_chat_reads_it_only_when_it_was_written_since() {
    let store = with_chats(3).await;
    let first = store.shared_chat_thread("c1").await.unwrap().unwrap();
    for _ in 0..10 {
        let again = store.shared_chat_thread("c1").await.unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &again));
    }
    assert_eq!(read(), 1);
    // Another chat is written.
    store.save_chat_thread(&chat("c2", 50, 4)).await.unwrap();
    store.shared_chat_thread("c1").await.unwrap();
    assert_eq!(read(), 0);
    // This one is, at the very time it had before.
    let mut same_time = chat("c1", 1, 3);
    same_time.messages[2].text = "changed".into();
    store.save_chat_thread(&same_time).await.unwrap();
    let after = store.shared_chat_thread("c1").await.unwrap().unwrap();
    assert_eq!((read(), after.messages[2].text.as_str()), (1, "changed"));
    store.delete_chat_thread("c1", Timestamp(60)).await.unwrap();
    assert!(store.shared_chat_thread("c1").await.unwrap().is_none());
    assert!(store.shared_chat_thread("nobody").await.unwrap().is_none());
}

/// Chats come, go, are renamed, pinned and written at the same moment as others, some with
/// what older versions saved. After each change a phone is told, to the byte, what it was
/// told when every look read every chat.
#[tokio::test]
async fn whatever_happens_to_the_chats_a_phone_is_told_the_same_as_before() {
    let store = empty().await;
    let mut seed = 7_u64;
    let mut next = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    for step in 0..400_i64 {
        let id = format!("c{}", next(14));
        let known = store.chat_thread(&id).await.unwrap();
        // Mostly later than everything, sometimes at the same time as another chat.
        let at = if next(3) == 0 { step - 2 } else { step };
        let mut thread = known.unwrap_or_else(|| ChatThread::new(id.clone(), Timestamp(at)));
        let change = next(9);
        match change {
            0 => {}
            1 => thread.pinned = !thread.pinned,
            2 => thread.title = format!("Renamed {step}"),
            // Drafts and team chats that were saved without a name of their own.
            3 => thread.title = NEW_CHAT_TITLE.into(),
            4 => {
                thread.title = "My team".into();
                thread.room = sovra_core::teams::TeamRoom::group(["priya", "morgan"]);
            }
            5 => thread.kind = ConversationKind::Scheduled,
            6 => thread.messages.clear(),
            _ => {
                let text = format!("said at {step}");
                let line = ChatMessage::user(format!("{id}-{step}"), text, "10:00");
                thread.messages.push(line);
                thread.updated_at = Timestamp(at);
            }
        }
        if change == 0 {
            store.delete_chat_thread(&id, Timestamp(at)).await.unwrap();
        } else {
            store.save_chat_thread(&thread).await.unwrap();
        }
        for limit in [4, MAX_PAGE] {
            // Now and then there is no look between two changes.
            if next(3) != 0 {
                let [now, before] = both_ways(&store, limit).await;
                assert_eq!(now, before, "step {step}, limit {limit}");
            }
        }
        assert_eq!(
            store.shared_chat_thread(&id).await.unwrap().as_deref(),
            store.chat_thread(&id).await.unwrap().as_ref(),
            "step {step}"
        );
    }
}

/// A look may begin before a save and end after it, or read while the save is under way.
/// Whoever looks once the save is done must see it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_save_during_a_look_leaves_no_older_copy_behind() {
    let store = with_chats(6).await;
    let saved = Arc::new(AtomicBool::new(false));
    let looks: Vec<_> = (0..3)
        .map(|_| {
            let (store, saved) = (store.clone(), Arc::clone(&saved));
            #[expect(clippy::disallowed_methods, reason = "the test ends these itself")]
            tokio::spawn(async move {
                while !saved.load(Ordering::SeqCst) {
                    store.shared_chat_thread("c2").await.unwrap();
                    store.chat_summaries(MAX_PAGE).await.unwrap();
                    tokio::task::yield_now().await;
                }
            })
        })
        .collect();
    for messages in 0..300 {
        // The time stays the same, so only the number tells one save from another.
        store
            .save_chat_thread(&chat("c2", 9, messages))
            .await
            .unwrap();
        let open = store.shared_chat_thread("c2").await.unwrap().unwrap();
        assert_eq!(open.messages.len(), messages);
        let list = store.chat_summaries(MAX_PAGE).await.unwrap();
        assert_eq!((list[0].id.as_str(), list[0].messages), ("c2", messages));
    }
    saved.store(true, Ordering::SeqCst);
    for look in looks {
        look.await.unwrap();
    }
}

#[tokio::test]
async fn what_is_read_while_a_chat_is_being_written_is_not_kept() {
    let store = with_chats(3).await;
    store.chat_summaries(MAX_PAGE).await.unwrap();
    let write = async {
        // Before the database has it.
        store.shared_chat_thread("c1").await.unwrap();
        store.chat_summaries(MAX_PAGE).await.unwrap();
        store
            .query(
                "UPDATE chat_thread SET messages_json = '[]' WHERE session_id = 'c1';",
                surrealdb::types::Object::default(),
            )
            .await
            .unwrap();
    };
    store.writing_chat("c1", write).await;
    let open = store.shared_chat_thread("c1").await.unwrap().unwrap();
    assert_eq!(open.messages.len(), 0);
    let [now, before] = both_ways(&store, MAX_PAGE).await;
    assert_eq!(now, before);
}

/// The database may do a write whose caller went away, at any time after that.
#[tokio::test]
async fn a_chat_whose_write_was_given_up_is_read_each_time() {
    let store = with_chats(3).await;
    let write = store.writing_chat("c1", std::future::pending::<()>());
    let given_up = tokio::time::timeout(std::time::Duration::from_millis(1), write).await;
    assert!(given_up.is_err());
    store.chat_summaries(MAX_PAGE).await.unwrap();
    read();
    for _ in 0..3 {
        store.shared_chat_thread("c1").await.unwrap();
        store.chat_summaries(MAX_PAGE).await.unwrap();
    }
    assert_eq!(read(), 6, "that chat, by both looks, and no other");
}

#[tokio::test]
async fn nothing_that_was_shown_outlives_the_store() {
    let store = with_chats(2).await;
    let open = Arc::downgrade(&store.shared_chat_thread("c1").await.unwrap().unwrap());
    let list = Arc::downgrade(&store.chat_summaries(MAX_PAGE).await.unwrap());
    assert!(open.upgrade().is_some() && list.upgrade().is_some());
    assert!(!format!("{store:?}").contains("About c1"));
    drop(store);
    assert!(open.upgrade().is_none() && list.upgrade().is_none());
}

/// Only the row that was written is read, not the whole history to find it.
#[tokio::test]
async fn the_chats_that_were_written_are_found_by_their_index() {
    let store = with_chats(20).await;
    let mut found = store
        .query(
            "SELECT session_id FROM chat_thread \
             WHERE session_id IN $chats AND deleted_at IS NONE EXPLAIN FULL;",
            ("chats", vec!["c3".to_owned()]),
        )
        .await
        .unwrap();
    let plan: Vec<surrealdb::types::Value> = found.take(0).unwrap();
    let plan = format!("{plan:?}");
    assert!(plan.contains("chat_thread_session"), "{plan}");
}

/// Which group a chat is for is read again after a restart, in the list of chats and in
/// the one chat a phone opens.
#[tokio::test]
async fn the_group_a_chat_is_for_is_kept_with_it() {
    use sovra_core::chat_group::ChatFor;
    use sovra_core::group::GroupId;
    let family = ChatFor::Group(GroupId([7; 32]));
    let store = empty().await;
    for (id, chat_for) in [
        ("home", family),
        ("mine", ChatFor::JustMe),
        ("new", ChatFor::Unchosen),
    ] {
        let mut chat = chat(id, 1, 2);
        chat.chat_for = chat_for;
        store.save_chat_thread(&chat).await.unwrap();
    }
    let kept = async |id: &str| {
        let listed = store.list_chat_threads(10).await.unwrap();
        let listed = listed.iter().find(|chat| chat.id == id).unwrap().chat_for;
        let opened = store.chat_thread(id).await.unwrap().unwrap().chat_for;
        assert_eq!(listed, opened, "{id}");
        opened
    };
    assert_eq!(kept("home").await, family);
    assert_eq!(kept("mine").await, ChatFor::JustMe);
    assert_eq!(kept("new").await, ChatFor::Unchosen);

    // A chat saved before there was a choice has no such field, and one that cannot be
    // read is for nobody's group.
    let set = async |change: &str| {
        let change = format!("UPDATE chat_thread {change} WHERE session_id = $chat_id;");
        (store.query(&change, ("chat_id", "home".to_owned())))
            .await
            .unwrap();
    };
    set("UNSET chat_for").await;
    assert_eq!(kept("home").await, ChatFor::Unchosen);
    set("SET chat_for = 'no group at all'").await;
    assert_eq!(kept("home").await, ChatFor::JustMe);
}
