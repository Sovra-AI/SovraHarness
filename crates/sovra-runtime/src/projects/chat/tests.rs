//! A project can change while a chat in it is being answered: somebody in the group
//! moves a task, or Sovra writes down what it just shared.

use sovra_core::Timestamp;
use sovra_core::chat_group::{FromGroup, SeenBy};
use sovra_core::file_index::{
    CatalogPage, FileHistory, FileHistoryQuery, HistoricalPassage, HistoryPassageRef, IndexError,
    IndexPassage, IndexQuery, PassageRef,
};
use sovra_core::group::{GroupId, Space};
use sovra_core::projects::{NoteRequest, ProjectSource, SharedPlace};

use super::*;
use crate::projects::Meetings;

const AT: Timestamp = Timestamp(1);
const FAMILY: GroupId = GroupId([3; 32]);
const GARDEN: &str = "garden";
const CHAT: &str = "chat";

type Meanwhile = Box<dyn FnOnce(&Shared) + Send>;

/// An index whose first answer takes as long as it takes for something else to happen.
struct Slow {
    shared: Arc<Shared>,
    meanwhile: std::sync::Mutex<Vec<Meanwhile>>,
}

impl std::fmt::Debug for Slow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slow").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl IndexedFiles for Slow {
    async fn folders(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        let next = self.meanwhile.lock().unwrap().pop();
        if let Some(happens) = next {
            happens(&self.shared);
        }
        Ok(Vec::new())
    }
    async fn catalogue(&self, _: CatalogQuery) -> Result<CatalogPage, IndexError> {
        Err(IndexError("not used".into()))
    }
    async fn search(&self, _: IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        Ok(Vec::new())
    }
    async fn read(&self, _: PassageRef) -> Result<IndexPassage, IndexError> {
        Err(IndexError("not used".into()))
    }
    async fn history(&self, _: FileHistoryQuery) -> Result<FileHistory, IndexError> {
        Err(IndexError("not used".into()))
    }
    async fn read_history(&self, _: HistoryPassageRef) -> Result<HistoricalPassage, IndexError> {
        Err(IndexError("not used".into()))
    }
}

fn place() -> SharedPlace {
    SharedPlace::new(FAMILY, Space::Group, GARDEN)
}

/// Garden, shared live with Family, with one chat and a folder to read. Its last change
/// still has to be shared.
fn shared() -> Arc<Shared> {
    let mut book = ProjectBook::default();
    book.create(GARDEN, "Garden", AT).unwrap();
    book.add_chat(GARDEN, CHAT, AT).unwrap();
    let folder = ProjectSource {
        path: "/plants".into(),
        kind: SourceKind::Folder,
        on: true,
        shared: false,
    };
    book.add_sources(GARDEN, None, vec![folder], AT).unwrap();
    book.add_shared_place(GARDEN, place(), AT).unwrap();
    let shared = Meetings::for_test(std::path::Path::new("/unused"), book).0;
    shared
        .apply(|book| Ok(vec![book.set_about(GARDEN, "Roses", AT)?]))
        .unwrap();
    shared
}

/// Sovra shared the change and writes that down.
fn is_shared(shared: &Shared) {
    shared
        .apply(|book| {
            let sent = book.get(GARDEN).unwrap().clone();
            Ok(vec![book.set_shared(&place(), &sent, AT)?])
        })
        .unwrap();
}

/// A turn of the chat, in which these things happen while it reads the project, the last
/// one first.
fn session(shared: &Arc<Shared>, meanwhile: Vec<Meanwhile>) -> Session {
    let (events, _) = async_channel::unbounded();
    Session {
        shared: shared.clone(),
        chat_id: CHAT.into(),
        project_id: GARDEN.into(),
        index: Some(Arc::new(Slow {
            shared: shared.clone(),
            meanwhile: std::sync::Mutex::new(meanwhile),
        })),
        artifacts: ArtifactRuntime::new(None, events, "/unused".into(), None),
        names: Vec::new(),
        turn: Some(FromGroup {
            group: FAMILY,
            seen_by: SeenBy::Everyone,
        })
        .into(),
        for_person: false,
    }
}

/// Regression: the AI added a task in a live project, Sovra shared it and wrote that down,
/// and the answer ended with "This chat’s project changed."
#[tokio::test]
async fn writing_down_what_was_shared_does_not_end_an_answer() {
    let shared = shared();
    let before = shared.gate.current().unwrap().get(GARDEN).unwrap().revision;
    let turn = session(&shared, vec![Box::new(is_shared)]);
    let read = turn.guidance(false).await.unwrap();
    assert!(read.now.contains("plants"), "{}", read.now);
    let after = shared.gate.current().unwrap();
    assert!(after.get(GARDEN).unwrap().revision > before);
    assert!(
        after.get(GARDEN).unwrap().shared_places[0]
            .waiting
            .is_empty()
    );
}

#[tokio::test]
async fn what_others_change_meanwhile_is_read_too() {
    let add = |title: &'static str| -> Meanwhile {
        Box::new(move |shared: &Shared| {
            shared
                .apply_from_group(|book| {
                    let board = book.get(GARDEN).unwrap().board.revision;
                    let action = BoardAction::Add {
                        title: title.into(),
                        details: String::new(),
                        column: sovra_core::projects::BoardColumn::ToDo,
                    };
                    Ok(vec![book.change_board(GARDEN, board, action, AT)?])
                })
                .unwrap();
        })
    };
    let shared = shared();
    let turn = session(&shared, vec![add("Water the roses"), add("Cut the hedge")]);
    let read = turn.guidance(false).await.unwrap();
    for title in ["Water the roses", "Cut the hedge"] {
        assert!(read.now.contains(title), "{title}: {}", read.now);
    }
    let turn = session(&shared, vec![add("Buy soil")]);
    let listed = turn.list(ProjectSection::Sources, 0).await.unwrap();
    let book = shared.gate.current().unwrap();
    assert_eq!(
        listed["board_revision"],
        book.get(GARDEN).unwrap().board.revision
    );
}

#[tokio::test]
async fn a_chat_that_was_moved_away_meanwhile_reads_nothing() {
    let shared = shared();
    let move_away: Meanwhile = Box::new(|shared: &Shared| {
        shared.apply(|book| Ok(book.remove_chat(CHAT, AT))).unwrap();
    });
    let turn = session(&shared, vec![move_away]);
    assert_eq!(turn.guidance(false).await.unwrap_err(), CHANGED);
    assert_eq!(turn.guidance(false).await.unwrap_err(), CHANGED);
}

/// A project that never stands still is not read for ever.
#[tokio::test]
async fn a_project_that_keeps_changing_is_given_up_at_some_time() {
    let shared = shared();
    let rename = |number: usize| -> Meanwhile {
        Box::new(move |shared: &Shared| {
            shared
                .apply_from_group(|book| {
                    Ok(vec![book.set_about(
                        GARDEN,
                        &format!("No. {number}"),
                        AT,
                    )?])
                })
                .unwrap();
        })
    };
    let turn = session(&shared, (0..200).map(rename).collect());
    assert_eq!(turn.guidance(false).await.unwrap_err(), CHANGED);
}

/// The same for a note the person types while Sovra shares the change before it.
#[tokio::test]
async fn writing_down_what_was_shared_does_not_refuse_a_note() {
    let shared = shared();
    let seen = shared.gate.current().unwrap().get(GARDEN).unwrap().clone();
    is_shared(&shared);
    let add = |title: &str| NoteRequest::CreateMeeting {
        title: title.into(),
        text: "Roses first.".into(),
    };
    let said = shared
        .write_chat_note(GARDEN, CHAT, &seen, add("Spring"))
        .await;
    assert!(said.unwrap().contains("Spring"));
    // Something else did change: what was typed may not be meant for it any more.
    let said = shared
        .write_chat_note(GARDEN, CHAT, &seen, add("Summer"))
        .await;
    assert_eq!(said.unwrap_err(), CHANGED);
}
