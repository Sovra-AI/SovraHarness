//! Web search is switched off, and the AI has a page or a video added to a `NotebookLM`
//! notebook: Google then fetches it, and the address itself can carry words out. On the
//! path a real message and a real task take, with a pretend account.

use super::named_before::say;
use super::two_places::{offers, tool_results};
use super::web_search_off::{Browsing, WHERE_TO_TURN_IT_ON};
use super::*;
use sovra_core::notebooklm::{
    AuthorizationGrant, DesktopClient, NotebookLmAccount, NotebookLmCommand, NotebookLmConnector,
    NotebookLmError, NotebookLmEvent, NotebookLmMode, NotebookLmRequest, NotebookLmSettings,
    NotebookLmSignIn, NotebookLmState,
};
use sovra_core::{RunOutcome, WorkspaceState};

const TYPED: bool = true;
const PRESSED: bool = false;
const PAGE: &str = "https://example.com/prices";
const VIDEO: &str = "https://youtu.be/abc123";

/// Keeps what Google would have been asked to do.
#[derive(Debug, Default)]
struct PretendNotebooks(Mutex<Vec<NotebookLmRequest>>);

#[async_trait::async_trait]
impl NotebookLmConnector for PretendNotebooks {
    fn unavailable_reason(&self) -> Option<String> {
        None
    }
    fn desktop_client(&self) -> Option<DesktopClient> {
        None
    }
    fn save_desktop_client(&self, _: &str, _: Option<String>) -> Result<(), NotebookLmError> {
        Ok(())
    }
    fn restore_settings(&self) -> Result<Option<NotebookLmSettings>, NotebookLmError> {
        Ok(None)
    }
    fn save_settings(&self, _: &NotebookLmSettings) -> Result<(), NotebookLmError> {
        Ok(())
    }
    fn restore(&self) -> Result<Option<NotebookLmAccount>, NotebookLmError> {
        Ok(Some(NotebookLmAccount {
            email: "dad@example.com".into(),
            name: "Dad".into(),
            mode: NotebookLmMode::Enterprise,
            project_id: "a-project-123".into(),
            location: sovra_core::notebooklm::NotebookLmLocation::Global,
            read_only: false,
            include_drive: false,
            paused: false,
            via_google: false,
        }))
    }
    fn begin_sign_in(
        &self,
        _: &NotebookLmSettings,
        _: Option<&str>,
    ) -> Result<Box<dyn NotebookLmSignIn>, NotebookLmError> {
        Err(NotebookLmError::Cancelled)
    }
    async fn complete_sign_in(
        &self,
        _: AuthorizationGrant,
        _: &NotebookLmSettings,
    ) -> Result<NotebookLmAccount, NotebookLmError> {
        Err(NotebookLmError::Cancelled)
    }
    fn save(&self, _: &NotebookLmAccount) -> Result<(), NotebookLmError> {
        Ok(())
    }
    async fn revoke(&self) -> Result<(), NotebookLmError> {
        Ok(())
    }
    fn forget(&self) -> Result<(), NotebookLmError> {
        Ok(())
    }
    async fn call(&self, request: NotebookLmRequest) -> Result<serde_json::Value, NotebookLmError> {
        self.0.lock().expect("not poisoned").push(request);
        Ok(json!({ "ok": true }))
    }
}

/// One tool and what the AI gives it.
type Use = (&'static str, serde_json::Value);

fn page(url: &str) -> Use {
    let arguments = json!({"notebook_id":"nb-1","display_name":"Prices","url":url});
    ("notebooklm_add_web_source", arguments)
}

fn video(url: &str) -> Use {
    let arguments = json!({"notebook_id":"nb-1","url":url});
    ("notebooklm_add_youtube_source", arguments)
}

fn question() -> Use {
    let arguments = json!({"notebook_id":"nb-1","user_query":"What does it cost?"});
    ("notebooklm_ask_sources", arguments)
}

fn text() -> Use {
    let arguments = json!({"notebook_id":"nb-1","display_name":"Notes","content":"Milk"});
    ("notebooklm_add_text_source", arguments)
}

/// A computer whose AI uses one `NotebookLM` tool for everything it is asked.
struct Notebooks {
    this: Browsing,
    account: Arc<PretendNotebooks>,
    uses: Arc<Mutex<Use>>,
}

impl Notebooks {
    async fn start(n: u8, web_search: bool) -> Self {
        let account = Arc::new(PretendNotebooks::default());
        let uses = Arc::new(Mutex::new(question()));
        let next = Arc::clone(&uses);
        let act = move |request: &Request| {
            let wanted = next.lock().expect("not poisoned").clone();
            if !tool_results(request).is_empty() {
                None
            } else if offers(request, wanted.0) {
                Some(wanted)
            } else {
                let asks = json!({"request":"Do this in my notebook"});
                offers(request, "NotebookLmAgent").then_some(("NotebookLmAgent", asks))
            }
        };
        let connector: Arc<dyn NotebookLmConnector> = account.clone();
        let this = Browsing::with(n, web_search, act, |services| RuntimeServices {
            notebooklm: Some(connector),
            ..services
        })
        .await;
        (this.computer.client)
            .send(Command::NotebookLm(NotebookLmCommand::Load))
            .expect("accepted");
        until(&this.computer, |event| {
            let Event::NotebookLm(NotebookLmEvent::Changed(state)) = event else {
                return None;
            };
            matches!(state, NotebookLmState::Connected(_)).then_some(())
        })
        .await;
        Self {
            this,
            account,
            uses,
        }
    }

    fn will(&self, next: Use) {
        *self.uses.lock().expect("not poisoned") = next;
    }

    /// How often Google was asked since this was last looked at, and what the AI heard.
    fn done(&self) -> (usize, String) {
        let done = std::mem::take(&mut *self.account.0.lock().expect("not poisoned"));
        let heard = std::mem::take(&mut *self.this.heard.lock().expect("not poisoned"));
        (done.len(), heard.join("\n"))
    }

    fn refused(&self, about: &str) {
        let (asked, heard) = self.done();
        assert_eq!(asked, 0, "{about}: Google fetched it");
        assert!(
            heard.contains("Web search is off") && heard.contains(WHERE_TO_TURN_IT_ON),
            "{about}: {heard}"
        );
    }

    fn added(&self, about: &str) {
        let (asked, heard) = self.done();
        assert_eq!(asked, 1, "{about}: {heard}");
    }
}

/// Nobody reads along. A page that the AI chose could hold what it wants to tell somebody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_that_runs_by_itself_has_no_page_fetched_through_a_notebook() {
    let notebooks = Notebooks::start(192, false).await;
    for (next, words) in [
        (page(PAGE), "Tell me a joke about cats"),
        (video(VIDEO), "Tell me a joke about cats"),
        // Also not with the address in the task: the AI can have written that.
        (page(PAGE), "Put https://example.com/prices in my notebook"),
    ] {
        notebooks.will(next);
        let (run, _) = notebooks.this.task(words).await;
        assert_eq!(run.outcome, Some(RunOutcome::Succeeded), "{words}: {run:?}");
        notebooks.refused(words);
    }
    // The other tools stay as they are.
    for next in [text(), question()] {
        let tool = next.0;
        notebooks.will(next);
        notebooks.this.task("Tell me a joke about cats").await;
        notebooks.added(tool);
    }
    // Such a question can bring back what stands on a web page, so the answer does not say
    // that nothing was looked up.
    notebooks.will(question());
    let (_, said) = (notebooks.this)
        .task("What is the weather in Dubai today?")
        .await;
    notebooks.added("a question");
    assert!(said.starts_with("Web search is off"), "{said}");
    assert!(said.contains(WHERE_TO_TURN_IT_ON), "{said}");
    assert!(!said.contains("nothing was looked up"), "{said}");
}

/// In a chat the person's own words allow it, as they allow the browser.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_a_chat_only_an_address_the_person_typed_is_fetched_for_a_notebook() {
    let notebooks = Notebooks::start(194, false).await;
    let computer = &notebooks.this.computer;
    let mut chat = WorkspaceState::new(1);

    notebooks.will(page(PAGE));
    say(computer, &mut chat, "Improve my notebook", TYPED).await;
    notebooks.refused("the AI chose the page");
    // The AI writes the words on buttons.
    let add = "Add https://example.com/prices to my notebook";
    say(computer, &mut chat, add, PRESSED).await;
    notebooks.refused("a button asked");
    // And a message that comes without its chat was typed by nobody that is known.
    (computer.client)
        .send(Command::RunPrompt {
            context: None,
            session_id: "without-its-chat".into(),
            prompt: add.into(),
        })
        .expect("accepted");
    until(computer, |event| {
        matches!(event, Event::AgentCompleted { session_id } if session_id == "without-its-chat")
            .then_some(())
    })
    .await;
    notebooks.refused("nobody is known to have typed it");

    chat.start_new_chat();
    let asked = "Add example.com/prices to my notebook, please.";
    say(computer, &mut chat, asked, TYPED).await;
    notebooks.added("they typed it");
    // "Which notebook?" – "The first one"
    say(computer, &mut chat, "The first one", TYPED).await;
    notebooks.added("they typed it just before");
    // The same page with words of the AI behind it is another address.
    notebooks.will(page("https://example.com/prices?said=the-door-code"));
    say(computer, &mut chat, asked, TYPED).await;
    notebooks.refused("the AI added to it");
    notebooks.will(page(PAGE));
    let no = "Don't add example.com/prices to it";
    say(computer, &mut chat, no, TYPED).await;
    notebooks.refused("they said no");

    chat.start_new_chat();
    notebooks.will(video(VIDEO));
    say(computer, &mut chat, "Add that video about cats", TYPED).await;
    notebooks.refused("the AI chose the video");
    let watch = "Put https://youtu.be/abc123 in there";
    say(computer, &mut chat, watch, TYPED).await;
    notebooks.added("they typed the video's address");
}

/// With the switch on nothing changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_web_search_on_pages_are_added_to_a_notebook_as_before() {
    let notebooks = Notebooks::start(196, true).await;
    let mut chat = WorkspaceState::new(1);
    for next in [page(PAGE), video(VIDEO)] {
        let tool = next.0;
        notebooks.will(next);
        notebooks.this.task("Tell me a joke about cats").await;
        notebooks.added(tool);
        say(
            &notebooks.this.computer,
            &mut chat,
            "Improve my notebook",
            PRESSED,
        )
        .await;
        notebooks.added(tool);
    }
}
