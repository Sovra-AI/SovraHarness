//! A skill the person keeps for themselves, and the AI that asks back before it puts it in
//! a task: whose words name the skill, over more than one message of a real chat.

use super::two_places::{OwnSkills, ai_that, offers, tool_results};
use super::*;
use sovra_core::WorkspaceState;

const REFUSED: &str = "is a skill that only the person starts";

/// Sends `words` from the window, as typed or by a button, and waits for the answer.
pub(super) async fn say(
    computer: &Computer,
    window: &mut WorkspaceState,
    words: &str,
    typed: bool,
) {
    let before = window.typing(typed);
    let prompt = window.submit_prompt(words).expect("sent");
    window.typing(before);
    (computer.client)
        .send(window.prompt_command(&prompt))
        .expect("accepted");
    let session = window.session_id.clone();
    tokio::time::timeout(WAIT, async {
        loop {
            let event = computer.events.recv().await.expect("runtime running");
            window.apply_event(&event);
            match event {
                Event::AgentCompleted { session_id } if session_id == session => break,
                Event::AgentError { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
    })
    .await
    .expect("an answer");
}

/// "Every Friday run /pay-bills" – "What time?" – "At 9": the skill is named in the
/// message before the last. It counts when the person typed it. When a button sent the
/// very same words, which the AI can have written, or somebody else did, it does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_skill_the_person_named_one_message_earlier_can_go_into_a_task() {
    let mut skill = sovra_core::skills::SkillCatalog::default()
        .find("read-files")
        .expect("a built-in skill")
        .clone();
    skill.name = "pay-bills".into();
    skill.title = "Pay the bills".into();
    skill.builtin = false;
    skill.auto_apply = false;
    skill.aliases.clear();
    skill.tools.clear();
    skill.kind = sovra_core::skills::SkillKind::Procedure;
    assert!(skill.only_when_picked());

    let requests = Arc::new(Mutex::new(Vec::new()));
    let heard = || requests.lock().expect("not poisoned").join("\n");
    let server = ai_that(&requests, |request| {
        if !request.body.to_string().contains("At 9") || !tool_results(request).is_empty() {
            return None;
        }
        if offers(request, "create_schedule") {
            return Some((
                "create_schedule",
                json!({"name":"Bills","cadence":"Fridays at 9","prompt":"/pay-bills now"}),
            ));
        }
        offers(request, "SchedulerAgent")
            .then(|| ("SchedulerAgent", json!({"request":"At 9, every Friday"})))
    });
    let diary = Arc::new(Diary::default());
    let (services, _models) = with_ai_and_memory(&server, &diary);
    let folder = tempfile::tempdir().expect("tempdir");
    let saved = folder.path().join("schedules.json");
    let computer = Computer::open_serving(
        &Arc::new(Network::default()),
        242,
        None,
        Arc::default(),
        Arc::default(),
        RuntimeServices {
            skills: Some(Arc::new(OwnSkills(skill))),
            schedules: Some(Arc::new(sovra_runtime::JsonScheduleStore::new(
                saved.clone(),
            ))),
            ..services
        },
    );
    choose_the_ai(&computer).await;
    let is_saved =
        || std::fs::read_to_string(&saved).is_ok_and(|tasks| tasks.contains("/pay-bills now"));

    // Somebody else names it on Telegram. Such a message comes without a chat, so nothing
    // in it counts as typed.
    let all = "At 9 every Friday run /pay-bills";
    let from_somebody = |session_id: String| Command::RunPrompt {
        context: None,
        session_id,
        prompt: all.into(),
    };
    let telegram = sovra_core::connections::telegram_session_id("77");
    (computer.client)
        .send(from_somebody(telegram))
        .expect("accepted");
    // No window sees that chat, so look at what the AI was asked.
    tokio::time::timeout(WAIT, async {
        while !heard().contains(all) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the AI read it");
    // The same where the AI does have the tool that makes tasks.
    (computer.client)
        .send(from_somebody("without-its-chat".into()))
        .expect("accepted");
    until(&computer, |event| {
        matches!(event, Event::AgentCompleted { session_id } if session_id == "without-its-chat")
            .then_some(())
    })
    .await;
    assert!(heard().contains(REFUSED), "the AI tried it: {}", heard());
    assert!(!is_saved(), "somebody else named the skill, not the person");
    requests.lock().expect("not poisoned").clear();

    let mut window = WorkspaceState::new(1);
    say(&computer, &mut window, "Every Friday run /pay-bills", false).await;
    say(&computer, &mut window, "At 9", true).await;
    assert!(!is_saved(), "a button named the skill, not the person");
    assert!(heard().contains(REFUSED), "the AI tried it: {}", heard());

    window.start_new_chat();
    say(&computer, &mut window, all, false).await;
    assert!(
        !is_saved(),
        "nor does a button in the message being answered"
    );

    window.start_new_chat();
    say(&computer, &mut window, "Every Friday run /pay-bills", true).await;
    assert!(!is_saved(), "the AI asked what time first");
    say(&computer, &mut window, "At 9", true).await;
    assert!(is_saved(), "the person named the skill in this chat");
}
