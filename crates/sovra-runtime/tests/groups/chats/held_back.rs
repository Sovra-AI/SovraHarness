//! A question whose words not everyone in the group may have. Nobody typed it: it stands on
//! a button, in a task, or an AI wrote it to look something up. It goes to none of the
//! group's other computers, neither to ask for notes nor to borrow an AI, and the person
//! is told.

use super::round_three::{say, window_of};
use super::two_places::{ai_that, offers, tool_results};
use super::*;
use sovra_core::AgUiWidget;
use sovra_core::group::{ChatJob, WorkError, WorkSettings};

/// What Gran told Dad alone.
const GRAN_SAYS: &str = "silver walnut";
const BUTTON: &str = "Pay from the silver walnut account";
const LOOK_IT_UP: &str = "Please look up who pays for the boiler";

/// Gran is in Family too, and told Dad something that Mum does not know.
async fn with_gran(n: u8) -> (TwoGroups, Computer) {
    let two = TwoGroups::start(n).await;
    two.mum.send(invite("Gran"));
    let gran = joined(&two.net, n + 4, two.mum.link().await, 3).await;
    gran.send(GroupCommand::Load);
    let roster = gran.roster(|state| state.people.len() == 3).await;
    let dad = roster.owner_of(&two.dad.device).expect("Dad").person;
    two.dad.send(GroupCommand::Switch { group: two.family });
    gran.send(GroupCommand::Share {
        text: format!("The boiler is paid from the {GRAN_SAYS} account"),
        about: Vec::new(),
        with: Some(dad),
    });
    two.dad.send(GroupCommand::Load);
    (two.dad).knowledge(|details| has(details, GRAN_SAYS)).await;
    (two, gran)
}

/// It makes a button of what Gran said, and looks that up when it is asked to.
fn ai_with_grans_words(heard: &Arc<Mutex<Vec<String>>>) -> Server {
    ai_that(heard, |request| {
        let body = request.body.to_string();
        if !tool_results(request).is_empty() {
            return None;
        }
        if body.contains(LOOK_IT_UP) {
            return offers(request, "search_saved_details")
                .then(|| ("search_saved_details", json!({"query": "walnut account"})));
        }
        let card = json!({
            "title":"Boiler","message":"Shall I?","confirm_action":"yes","confirm_label":BUTTON,
        });
        (body.contains(GRAN_SAYS) && !body.contains(BUTTON) && offers(request, "render_confirm"))
            .then_some(("render_confirm", card))
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_button_with_one_persons_words_asks_nobody_and_says_so() {
    let (two, _gran) = with_gran(110).await;
    let two = (two.with_this_ai(110, ai_with_grans_words, |services| services)).await;
    let mut window = window_of(&two, two.family);
    let question = "How is the boiler paid?";
    let (_, asked) = say(&two, &mut window, question, true).await;
    let mum = two.mum.device;
    assert!(
        asked
            .iter()
            .any(|(to, words)| *to == mum && words == question),
        "what Dad typed is his to ask: {asked:?}"
    );
    assert_eq!(window.group_not_asked(), None);

    let (heard, asked) = say(&two, &mut window, BUTTON, false).await;
    assert!(heard.contains(GRAN_SAYS), "this computer's own notes count");
    assert!(heard.contains("other computers of the group were not asked"));
    assert_eq!(asked, [], "nobody else was asked");
    let why = window.group_not_asked().expect("Dad is told");
    assert!(why.contains("Family were not asked"), "{why}");

    let next = "When is the boiler serviced?";
    let (_, asked) = say(&two, &mut window, next, true).await;
    assert!(asked.contains(&(mum, next.to_owned())), "{asked:?}");
    assert_eq!(
        window.group_not_asked(),
        None,
        "it is over with the next one"
    );
}

/// The chat is for Work by now, and what is pressed was written for Family.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_button_for_another_group_asks_nobody_and_says_so() {
    let two = TwoGroups::start(130).await;
    let mut window = window_of(&two, two.family);
    say(&two, &mut window, "When is the boiler serviced?", true).await;
    assert!(window.choose_chat_group(Some(two.work)));
    let words = format!("Call {FAMILY_SAYS} about the boiler");
    let (heard, asked) = say(&two, &mut window, &words, false).await;
    assert!(!heard.contains(WORK_SAYS), "nothing of Work is read for it");
    assert_eq!(asked, [], "and nobody there is asked");
    let why = window.group_not_asked().expect("Dad is told");
    assert!(why.contains("Work were not asked"), "{why}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_an_ai_looks_up_is_asked_only_of_a_group_that_may_have_it() {
    // Everything Dad has of Family is everyone's there.
    let two = TwoGroups::start(118).await;
    let two = (two.with_this_ai(118, ai_with_grans_words, |services| services)).await;
    let mut window = window_of(&two, two.family);
    let (_, asked) = say(&two, &mut window, LOOK_IT_UP, true).await;
    let looked_up = |asked: &[(DeviceId, String)]| {
        (asked.iter())
            .filter(|(_, words)| words.contains("walnut"))
            .count()
    };
    assert!(looked_up(&asked) > 0, "as before: {asked:?}");
    drop(two);

    let (two, _gran) = with_gran(122).await;
    let two = (two.with_this_ai(122, ai_with_grans_words, |services| services)).await;
    let mut window = window_of(&two, two.family);
    let (heard, asked) = say(&two, &mut window, LOOK_IT_UP, true).await;
    assert!(
        heard.contains("call-search_saved_details"),
        "it was looked up"
    );
    assert_eq!(looked_up(&asked), 0, "Gran told Dad alone: {asked:?}");
    assert!(asked.iter().any(|(_, words)| words == LOOK_IT_UP));
    assert!(heard.contains("other computers of the group were not asked"));
    assert_eq!(window.group_not_asked(), None, "Dad's question was asked");
}

/// An AI on another computer that keeps what it was sent.
struct Reads(Arc<Mutex<Vec<String>>>);
#[async_trait::async_trait]
impl sovra_core::group::WorkModel for Reads {
    async fn answer(
        &self,
        job: ChatJob,
        out: &(dyn for<'a> Fn(&'a str) + Send + Sync),
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<(), WorkError> {
        self.0
            .lock()
            .expect("not poisoned")
            .push(format!("{job:?}"));
        out("Answered.");
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_borrowed_ai_is_not_sent_what_its_owner_may_not_have() {
    let net = Arc::new(Network::default());
    let read = Arc::new(Mutex::new(Vec::new()));
    let mum = Computer::start_with(&net, 126, Some(Arc::new(Reads(read.clone()))));
    mum.send(GroupCommand::Create {
        name: "Family".into(),
        your_name: "Mum".into(),
        computer_name: "PC".into(),
    });
    mum.roster(|state| state.name == "Family").await;
    mum.send(GroupCommand::SetWork(WorkSettings {
        help_others: true,
        use_group: false,
    }));
    mum.wait(|event| match event {
        GroupEvent::Work { settings, .. } if settings.help_others => Some(()),
        _ => None,
    })
    .await;
    mum.send(invite("Dad"));
    let link = mum.link().await;
    let nothing = listening_ai(&Arc::default());
    let (services, _models) = with_ai_and_memory(&nothing, &Arc::new(Diary::default()));
    // Dad has chosen no AI.
    let dad = Computer::open_serving(&net, 127, None, Arc::default(), Arc::default(), services);
    until(&dad, |event| {
        matches!(event, Event::Models(ModelEvent::LayaStatus(_))).then_some(())
    })
    .await;
    dad.send(GroupCommand::Join {
        link,
        computer_name: "Dad's PC".into(),
    });
    let family = dad.roster(|state| state.name == "Family").await.group;
    dad.send(GroupCommand::SetWork(WorkSettings {
        help_others: false,
        use_group: true,
    }));
    dad.groups(|groups| (groups.iter()).any(|one| one.group == family && one.can_borrow_ai))
        .await;

    let everyone = FromGroup {
        group: family,
        seen_by: SeenBy::Everyone,
    };
    let two_people = Space::pair(
        sovra_core::group::PersonId([3; 32]),
        sovra_core::group::PersonId([4; 32]),
    );
    let few = FromGroup {
        group: family,
        seen_by: SeenBy::Only(two_people),
    };
    let work = FromGroup {
        group: GroupId([9; 32]),
        seen_by: SeenBy::Everyone,
    };
    // A chat with an earlier answer from Gran's words. Gives back what Mum's computer was
    // sent, and the card in the chat when nobody answered.
    let ask = async |chat_for: ChatFor, from: Option<FromGroup>| {
        read.lock().expect("not poisoned").clear();
        let mut before = ChatMessage::user("q0", "How is the boiler paid?", "now");
        before.mark_from(few);
        let earlier = format!("From the {GRAN_SAYS} account.");
        let mut question = ChatMessage::user("q1", QUESTION, "now");
        if let Some(from) = from {
            question.words_are_from(from);
        }
        let said = [
            before,
            ChatMessage::assistant("a0", earlier, "now", Vec::new()),
            question,
        ];
        let context = ConversationContext::before_current_turn(&said).for_chat(chat_for);
        (dad.client)
            .send(Command::RunPrompt {
                context: Some(context),
                session_id: "chat".into(),
                prompt: QUESTION.into(),
            })
            .expect("accepted");
        let mut card = None;
        until(&dad, |event| match event {
            Event::AgUiSurface {
                widget: widget @ AgUiWidget::Components { .. },
                ..
            } => {
                card = Some(format!("{widget:?}"));
                None
            }
            Event::AgentCompleted { .. } => Some(()),
            Event::AgentError { message, .. } => panic!("{message}"),
            _ => None,
        })
        .await;
        (read.lock().expect("not poisoned").clone(), card)
    };
    let for_family = ChatFor::Group(family);
    for from in [None, Some(everyone)] {
        let (sent, card) = ask(for_family, from).await;
        assert!(
            sent.len() == 1 && sent[0].contains(QUESTION),
            "{from:?}: {sent:?}"
        );
        assert!(!sent[0].contains(GRAN_SAYS), "only the question: {sent:?}");
        assert_eq!(card, None);
    }
    for (chat_for, from) in [
        (for_family, few),
        (ChatFor::Unchosen, few),
        (ChatFor::JustMe, everyone),
        (for_family, work),
    ] {
        let (sent, card) = ask(chat_for, Some(from)).await;
        assert_eq!(sent, [] as [&str; 0], "{chat_for:?} {from:?}");
        let card = card.expect("the chat says why");
        assert!(card.contains("No other computer was asked"), "{card}");
        assert!(card.contains("Connect an AI in Models"), "{card}");
    }
}
