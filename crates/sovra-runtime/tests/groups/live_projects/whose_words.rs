//! What a project gives to a group when its chats and saved work can hold the words of
//! another one: a live project gives nothing of them, and a one-time copy what the person
//! ticked after they were told.

use sovra_core::artifacts::{Artifact, ArtifactDraft, ArtifactKind, ArtifactSource};
use sovra_core::chat_group::{FromGroup, SeenBy, ShareTo, Who};
use sovra_core::{ChatMessage, ChatThread};

use super::*;

const FAMILY: GroupId = GroupId([1; 32]);
const TILES: &str = "tiles";
const PAINT: &str = "paint";
/// Words of Family, in the chat about tiles and in the list saved from it.
const SECRET: &str = "purple anchor";

fn answered(chat: &str, words: &str, from: Option<FromGroup>) -> ChatThread {
    let mut question = ChatMessage::user("q", "What did we choose?", "now");
    if let Some(from) = from {
        question.mark_from(from);
    }
    let answer = ChatMessage::assistant("a", words, "now", Vec::new());
    let mut thread = ChatThread::new(chat, Timestamp(1));
    thread.messages = vec![question, answer];
    thread
}

fn list(chat: &str, words: &str, from: Option<FromGroup>) -> Artifact {
    let mut source = ArtifactSource {
        session_id: chat.into(),
        ..ArtifactSource::default()
    };
    source.mark_from(from);
    let draft = ArtifactDraft {
        title: format!("List of {chat}"),
        kind: ArtifactKind::Document,
        language: String::new(),
        content: words.into(),
        source,
    };
    Artifact::from_draft(format!("{chat}-list"), draft, Timestamp(1))
}

/// A garden with two chats and something saved in each. One of them is from Family.
fn garden_with_familys_words() -> Arc<Records> {
    let familys = Some(FromGroup {
        group: FAMILY,
        seen_by: SeenBy::Everyone,
    });
    let mut book = ProjectBook::default();
    book.create(GARDEN, "Garden", Timestamp(1)).expect("made");
    let mut garden = book.get(GARDEN).expect("made").clone();
    garden.chats = vec![TILES.into(), PAINT.into()];
    let records = Records {
        chats: vec![
            answered(TILES, SECRET, familys),
            answered(PAINT, "green door", None),
        ],
        artifacts: vec![
            list(TILES, SECRET, familys),
            list(PAINT, "green list", None),
        ],
        ..Records::default()
    };
    records.keep(garden.row().expect("row"));
    Arc::new(records)
}

/// The rule holds where things are sent, whatever a page shows: a live project has no
/// place for a chat or for saved work, ticked or not, now or with a later change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_project_never_sends_its_chats_or_saved_work() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let boss = start_with(&net, 190, root.path(), Some(garden_with_familys_words()));
    boss.send(GroupCommand::Create {
        name: "Work".into(),
        your_name: "Boss".into(),
        computer_name: "Desk".into(),
    });
    let work = boss.roster(|state| state.name == "Work").await.group;
    let colleague = start(&net, 191, root.path());
    let_in(&boss, &colleague, "Colleague").await;
    boss.project(ProjectCommand::Load);
    let everything = LiveChoice {
        meetings: true,
        archived: true,
    };
    share(&boss, work, everything);
    boss.live(|live| live.project_uid == GARDEN).await;
    save_meeting(&boss, 0, "We chose a door.").await;
    boss.add_task(GARDEN, 0, "Dig a pond");
    let live = (colleague
        .live(|live| titles(live).contains(&"Dig a pond") && !live.meetings.is_empty()))
    .await;
    let all = format!("{live:?}");
    for words in [SECRET, "green door", "green list", "List of"] {
        assert!(!all.contains(words), "{words}: {all}");
    }
    holds_only_its_own(&boss, &colleague, work, &[SECRET]).await;
}

fn copy_for(group: GroupId) -> ProjectCommand {
    ProjectCommand::PrepareShare {
        id: GARDEN.into(),
        request: 1,
        board: false,
        person: "Mum".into(),
        to: ShareTo {
            group,
            who: Who::Everyone,
        },
        saved: true,
        chats: vec![PAINT.into()],
        anyway: BTreeSet::new(),
    }
}

/// Regression: **Saved work** took all of it along, and a chat went with one tick, without
/// a look at whose words they can hold.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_takes_familys_words_to_work_only_when_they_were_ticked_for_that() {
    let root = tempfile::tempdir().expect("tempdir");
    let net = Arc::new(Network::default());
    let mum = start_with(&net, 192, root.path(), Some(garden_with_familys_words()));
    mum.project(ProjectCommand::Load);
    let text = async |command: ProjectCommand| {
        mum.project(command);
        mum.project_event(|event| match event {
            ProjectEvent::ShareReady { text, .. } => Some(Ok(text)),
            ProjectEvent::Failed { message, .. } => Some(Err(message)),
            _ => None,
        })
        .await
    };
    let work = GroupId([2; 32]);

    let copy = text(copy_for(work)).await.expect("a copy");
    assert!(copy.contains("green door") && copy.contains("green list"));
    assert!(!copy.contains(SECRET), "{copy}");

    // A chat that was ticked before it got Family's words is not sent without a new look.
    let mut early = copy_for(work);
    if let ProjectCommand::PrepareShare { chats, .. } = &mut early {
        chats.push(TILES.into());
    }
    let why = text(early).await.expect_err("not without a new look");
    assert!(why.contains("may not have seen"), "{why}");

    for (ticked, chat, saved) in [(TILES, true, false), ("tiles-list", false, true)] {
        let mut told = copy_for(work);
        if let ProjectCommand::PrepareShare { anyway, .. } = &mut told {
            anyway.insert(ticked.into());
        }
        let copy = text(told).await.expect("a copy");
        assert!(copy.contains(SECRET), "{ticked}");
        assert_eq!(copy.contains("What did we choose?\n\nSovra: purple"), chat);
        assert_eq!(copy.contains("List of tiles"), saved);
    }

    // Family has seen all of it.
    let copy = text(copy_for(FAMILY)).await.expect("a copy");
    assert!(copy.contains("List of tiles") && copy.contains("green list"));
}
