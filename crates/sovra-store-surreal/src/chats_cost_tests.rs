//! What reading and saving whole chats costs. A measurement, to be run by name:
//! `cargo test -p sovra-store-surreal --lib what_whole_chats_cost -- --ignored --nocapture`

use std::time::{Duration, Instant};

use futures::StreamExt as _;
use sovra_core::{ChatMessage, ChatThread, MemoryStore, Timestamp};

use crate::{StoreConfig, SurrealStore};

fn chat(id: &str, updated: i64, messages: usize, letters: usize) -> ChatThread {
    let mut chat = ChatThread::new(id, Timestamp(updated));
    chat.title = format!("About {id}");
    for index in 0..messages {
        let text = format!("line {index} of {id} ") + &"word ".repeat(letters / 5);
        chat.messages
            .push(ChatMessage::user(format!("{id}-{index}"), text, "10:00"));
    }
    chat
}

fn middle(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement, to be run by name"]
async fn what_whole_chats_cost() {
    let folder = std::env::temp_dir().join(format!("sovra-chats-cost-{}", std::process::id()));
    let store = SurrealStore::open(StoreConfig::on_disk(&folder))
        .await
        .unwrap();
    let ids: Vec<String> = (0..200).map(|n| format!("c{n}")).collect();
    for (n, id) in ids.iter().enumerate() {
        let chat = chat(id, i64::try_from(n).unwrap(), 100, 600);
        store.save_chat_thread(&chat).await.unwrap();
    }
    let (mut one_by_one, mut eight, mut together) = (vec![], vec![], vec![]);
    for _ in 0..7 {
        let start = Instant::now();
        for id in &ids {
            store.chat_thread(id).await.unwrap().unwrap();
        }
        one_by_one.push(start.elapsed());
        let start = Instant::now();
        let read = futures::stream::iter(&ids)
            .map(|id| store.chat_thread(id))
            .buffered(8)
            .collect::<Vec<_>>()
            .await;
        assert_eq!(read.len(), 200);
        eight.push(start.elapsed());
        let start = Instant::now();
        assert_eq!(store.list_chat_threads(200).await.unwrap().len(), 200);
        together.push(start.elapsed());
    }
    println!(
        "200 chats of 100 messages: one by one {:?}, eight at a time {:?}, in one question {:?}",
        middle(one_by_one),
        middle(eight),
        middle(together)
    );

    let picture: Vec<u8> = (0..40_000_u32)
        .map(|n| u8::try_from((n.wrapping_mul(2_654_435_761) >> 13) & 255).unwrap())
        .collect();
    for (name, pictures) in [("no pictures", 0), ("20 pictures", 20)] {
        let mut chat = chat("p", 1_000, 100, 600);
        for message in chat.messages.iter_mut().take(pictures) {
            message.attachments.push(sovra_core::files::Attachment {
                id: "a".repeat(32),
                name: "photo.png".into(),
                mime_type: "image/png".into(),
                size_bytes: 1,
                purpose: sovra_core::files::ModelPurpose::Images,
                sections: 0,
                note: None,
                thumbnail: picture.clone(),
            });
        }
        let size = serde_json::to_string(&chat.messages).unwrap().len();
        let (mut saves, mut loads) = (vec![], vec![]);
        for _ in 0..15 {
            chat.updated_at = Timestamp(chat.updated_at.0 + 1);
            let start = Instant::now();
            store.save_chat_thread(&chat).await.unwrap();
            saves.push(start.elapsed());
            let start = Instant::now();
            store.chat_thread("p").await.unwrap().unwrap();
            loads.push(start.elapsed());
        }
        println!(
            "one chat with {name}: {} KB saved, save {:?}, read {:?}",
            size / 1024,
            middle(saves),
            middle(loads)
        );
    }
    drop(store);
    let _ = std::fs::remove_dir_all(&folder);
}
