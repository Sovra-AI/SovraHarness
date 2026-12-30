import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
sub('crates/sovra-ui/tests/styling/workflow_questions.rs',[
('''/// Which app is handed the answer is said right above it''','''/// Whoever unlocks Sovra need not be who locked it, and what is shown then may have gone
/// on. So a lock takes every workflow off the window, the card that waits for a yes with
/// them, and the window asks for them again when it is open to somebody.
#[gpui_kit::test]
fn a_lock_takes_every_workflow_off_the_window_and_it_asks_again_afterwards(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    ask(&desk, cx, &[short(&model, "r1", "sure")]);
    desk.with(cx, |window, _| assert!(there(window, part(0, "no"))));
    let send = |event, cx: &mut TestAppContext| {
        desk.events.send_blocking(event).unwrap();
        settle(cx);
    };
    send(Event::Vault(VaultEvent::Locked), cx);
    desk.shell.read_with(cx, |shell, _| {
        let workspace = shell.workspace();
        assert_eq!(workspace.route, ScreenRoute::Unlock);
        assert!(workspace.workflow_desk.workflows.is_empty());
        assert!(workspace.workflow_desk.open.is_none());
        assert!(workspace.workflow_beside.is_none());
        assert!(workspace.workflow_runs.questions.is_empty());
        assert!(workspace.workflow_runs.set_times.is_empty());
        assert!(workspace.workflow_runs.latest.is_empty());
    });
    everything(&desk);

    send(Event::Vault(VaultEvent::Unlocked), cx);
    send(
        Event::Auth(AuthEvent::Loaded {
            session: Some(AuthSession {
                account_id: "acct-sam".into(),
                email: "sam@example.com".into(),
                full_name: "Sam".into(),
                provider: AuthProvider::Password,
                signed_in_at: Timestamp(10),
            }),
            has_accounts: true,
            google_ready: false,
        }),
        cx,
    );
    let sent = everything(&desk);
    assert!(
        sent.contains(&Command::WorkflowDesk(DeskCommand::List)),
        "{sent:?}"
    );
    desk.with(cx, |window, _| assert!(!there(window, part(0, "no"))));
}

/// Which app is handed the answer is said right above it'''),
('''use sovra_core::{ChatThread, Event, NavTab, Timestamp};
''','''use sovra_core::{
    AuthEvent, AuthSession, ChatThread, Command, Event, NavTab, ScreenRoute, Timestamp, VaultEvent,
};
'''),
('''use sovra_core::workflow_desk::{PersonAt, WorkflowRow};
''','''use sovra_core::workflow_desk::{DeskCommand, PersonAt, WorkflowRow};
'''),
('''use sovra_core::group::ContentHash;
''','''use sovra_core::auth::AuthProvider;
use sovra_core::group::ContentHash;
'''),
('''use super::workflow_running::{asked, hear,''','''use super::workflow_running::{asked, everything, hear,'''),
('''    second_press, step, there, wait, wheel,
''','''    second_press, settle, step, there, wait, wheel,
'''),
])
