//! The Groups tab: the explanation, the start/join choice, each page inside a group,
//! end to end through the shell with a scripted runtime.

use std::collections::BTreeSet;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};
use sovra_core::artifacts::{
    Artifact, ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactKind,
};
use sovra_core::group::{
    AskRecord, DetailStatus, DeviceId, FederatedSettings, GroupAnswer, GroupCommand, GroupEvent,
    GroupId, GroupProblem, GroupState, MembershipBody, OpHash, PersonId, Role, SharedArtifact,
    SharedDetail, Signature, SignatureVerifier, UnsignedOp, fold,
};
use sovra_core::models::InterfaceScale;
use sovra_core::{Command, Event, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

/// Rosters are folded for real; only signature checking is waived in this UI test.
struct AcceptAll;

impl SignatureVerifier for AcceptAll {
    fn verify(&self, _: &DeviceId, _: &[u8], _: &Signature) -> bool {
        true
    }
}

pub(crate) const MUM: DeviceId = DeviceId([1; 32]);
pub(crate) const DAD: DeviceId = DeviceId([2; 32]);

pub(crate) fn family() -> GroupState {
    let (group, ops) = family_ops();
    fold(group, &ops, &AcceptAll)
}

/// The signed history behind `family`, to extend in a test.
fn family_ops() -> (GroupId, Vec<sovra_core::group::MembershipOp>) {
    let nonce = [9; 16];
    let group = GroupId::derive(&MUM, &nonce);
    let unsigned = UnsignedOp {
        group,
        author: MUM,
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(1),
        body: MembershipBody::Genesis {
            name: "Family".into(),
            nonce,
            founder: PersonId([10; 32]),
            founder_name: "Mum".into(),
            device_name: "Mum's laptop".into(),
        },
    };
    let mut ops = vec![unsigned.sign(Signature([0; 64]))];
    for body in [
        MembershipBody::AddPerson {
            person: PersonId([20; 32]),
            name: "Dad".into(),
            role: Role::Member,
        },
        MembershipBody::AddDevice {
            person: PersonId([20; 32]),
            device: DAD,
            name: "Dad's desktop".into(),
        },
    ] {
        let draft = fold(group, &ops, &AcceptAll).draft(MUM, Timestamp(2), body);
        ops.push(draft.sign(Signature([0; 64])));
    }
    (group, ops)
}

fn dads_detail() -> SharedDetail {
    SharedDetail {
        id: OpHash([7; 32]),
        text: "The boiler service is booked for 12 March".into(),
        about: Vec::new(),
        author: DAD,
        person: Some(PersonId([20; 32])),
        shared_by: "Dad".into(),
        computer: "Dad's desktop".into(),
        shared_at: Timestamp(3),
        valid_at: None,
        replaces: Vec::new(),
        status: DetailStatus::Current,
        agreed_by: BTreeSet::new(),
        from_former_member: false,
        space: sovra_core::group::Space::Group,
    }
}

fn open(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (
    WindowHandle<Root>,
    Entity<Shell>,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    settle(cx);
    (window, shell.expect("shell opened"), commands, events)
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn group_event(events: &async_channel::Sender<Event>, event: GroupEvent) {
    events
        .send_blocking(Event::Group(Box::new(event)))
        .expect("headless test fixture is available");
}

/// Opens one page inside the group, as a person pressing its button would. The
/// rarely used pages sit behind "More…", so open that first when needed.
fn page(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App, id: &str) {
    let button = gpui_kit::SharedString::from(format!("groups-page-{id}"));
    if window.try_find(button.clone()).is_none() {
        press(window, cx, "groups-more-pages");
    }
    press(window, cx, button);
}

/// Scrolls the Groups page until the control is fully on screen, then clicks it.
fn press(
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
    id: impl Into<gpui_kit::ElementId>,
) {
    let button: gpui_kit::ElementId = id.into();
    for _ in 0..60 {
        let pane = window.find("groups-scroll").bounds();
        let target = window.find(button.clone()).bounds();
        if target.top() >= pane.top() && target.bottom() <= pane.bottom() {
            break;
        }
        let dy = if target.top() < pane.top() { 80. } else { -80. };
        window.scroll(
            "groups-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(dy))),
            cx,
        );
        window.render_frame(cx);
    }
    window.click(button, cx);
    window.render_frame(cx);
}

fn drain(commands: &async_channel::Receiver<Command>) -> Vec<Command> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

#[gpui_kit::test]
fn a_computer_outside_a_group_can_start_one_or_join_one(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: None,
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert!(window.try_find("groups-intro").is_none());
        press(window, cx, "groups-explain");
        assert!(
            window.find("groups-intro").visible(),
            "it says what a group is"
        );
        assert!(window.find("groups-how-it-works").visible());
        assert!(window.find("groups-privacy").visible());
        assert!(window.find("groups-start").visible());
        assert!(window.find("groups-join").visible());
        assert!(
            window.try_find("groups-create").is_none(),
            "one choice at a time: the form waits until a path is picked"
        );
        window.click("groups-choose-start", cx);
        window.render_frame(cx);
        assert!(window.find("groups-start-name").visible());
        assert!(window.try_find("groups-intro").is_none());
        window.click("groups-create", cx);
        window.click("groups-setup-back", cx);
        window.render_frame(cx);
        window.click("groups-choose-join", cx);
        window.render_frame(cx);
        window.click("groups-join-button", cx);
    })
    .expect("window open");
    let sent = drain(&commands);
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::Group(GroupCommand::Create { .. })))
    );
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::Group(GroupCommand::Join { .. })))
    );
}

#[gpui_kit::test]
fn the_group_shows_who_is_in_it_and_what_was_shared(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(&events, GroupEvent::Knowledge(vec![dads_detail()]));
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert!(window.find("groups-header").visible());
        assert!(
            window.find("groups-pane-notes").visible(),
            "a group with people in it opens on the shared notes"
        );
        assert!(window.find(("groups-detail", 0usize)).visible());
        window.click("groups-share-input", cx);
        window.input("A note for the group", cx);
        window.render_frame(cx);
        window.click("groups-share", cx);
        window.click(("groups-agree", 0usize), cx);
        page(window, cx, "people");
        assert!(window.find("groups-roster").visible());
        assert!(window.find(("groups-person", 0usize)).visible());
        assert!(window.find(("groups-person", 1usize)).visible());
        page(window, cx, "invite");
        assert!(
            window.find("groups-invite-member").visible(),
            "Mum is an admin"
        );
        press(window, cx, "groups-more-invite");
        window.click("groups-invite-computer", cx);
    })
    .expect("window open");
    let sent = drain(&commands);
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::Group(GroupCommand::Share { .. })))
    );
    assert!(sent.contains(&Command::Group(GroupCommand::Agree {
        detail: OpHash([7; 32])
    })));
    assert!(sent.contains(&Command::Group(GroupCommand::InviteComputer)));

    // An invite link appears with a Copy button.
    group_event(
        &events,
        GroupEvent::InviteReady {
            link: "sovra://join/example".into(),
            expires_at: Timestamp(i64::MAX / 2),
            qr: vec![vec![true, false], vec![false, true]],
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("groups-invite-link").visible());
        assert!(window.find("groups-copy-link").visible());
        assert!(
            window.find("groups-invite-qr").visible(),
            "the link as a QR code"
        );
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("sovra://join/example".into()),
            "the confirmed invite is copied automatically"
        );
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("other text".into()));
        window.click("groups-copy-link", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("sovra://join/example".into())
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn groups_fit_the_minimum_window_a_wide_window_and_double_text(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (window, shell, _commands, events) = open(cx, width, height);
            group_event(
                &events,
                GroupEvent::Loaded {
                    this_computer: MUM,
                    group: Some(family()),
                },
            );
            group_event(&events, GroupEvent::Knowledge(vec![dads_detail()]));
            group_event(&events, GroupEvent::Audit(audit_summary()));
            settle(cx);
            group_event(
                &events,
                GroupEvent::InviteReady {
                    link: format!("sovra://join/{}", "a".repeat(1000)),
                    expires_at: Timestamp(i64::MAX / 2),
                    qr: Vec::new(),
                },
            );
            settle(cx);
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
                window.render_frame(cx);
                let column = window.find("groups-column").bounds();
                for (open, ids) in [
                    (
                        "notes",
                        &[
                            "settings-groups",
                            "groups-header",
                            "groups-pages",
                            "groups-knowledge",
                            "groups-share-status",
                        ][..],
                    ),
                    ("people", &["groups-roster"][..]),
                    (
                        "invite",
                        &["groups-invites", "groups-copy-link", "groups-invite-member"][..],
                    ),
                    ("ask", &["groups-federated"][..]),
                    ("history", &["groups-audit", "groups-audit-headline"][..]),
                    ("departments", &["groups-departments"][..]),
                ] {
                    page(window, cx, open);
                    for id in ids {
                        let bounds = window.find(*id).bounds();
                        assert!(
                            bounds.size.width <= column.size.width + px(1.),
                            "{width}x{height}@{scale}: {id} is wider than the groups column"
                        );
                        assert!(
                            bounds.origin.x >= column.origin.x - px(1.),
                            "{width}x{height}@{scale}: {id} starts outside the groups column"
                        );
                    }
                }
            })
            .expect("window open");
            cx.update_window(window.into(), |_, window, cx| {
                page(window, cx, "notes");
                press(window, cx, "groups-share-input");
                window.input("A short note", cx);
                window.render_frame(cx);
                press(window, cx, "groups-share");
            })
            .expect("window open");
            let mut shared = dads_detail();
            shared.author = MUM;
            shared.id = OpHash([8; 32]);
            shared.text = "A short note".into();
            group_event(&events, GroupEvent::Knowledge(vec![shared]));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let column = window.find("groups-column").bounds();
                let button = window.find("groups-new-note").bounds();
                assert!(button.left() >= column.left() - px(1.));
                assert!(button.right() <= column.right() + px(1.));
                press(window, cx, "groups-new-note");
            })
            .expect("window open");
        }
    }
}

fn audit_summary() -> sovra_core::swarm::audit::AuditSummary {
    sovra_core::swarm::audit::AuditSummary {
        records: 2,
        checked: true,
        fingerprint: "3f2a9c01".into(),
        shared: 1,
        given_out: 1,
        recent: vec![
            sovra_core::swarm::audit::AuditLine {
                at: Timestamp(6),
                words: format!("Gave a memory to {}'s helpers", "Dad ".repeat(80)),
            },
            sovra_core::swarm::audit::AuditLine {
                at: Timestamp(5),
                words: "Shared a detail with the group".into(),
            },
        ],
        other_computers: 3,
        other_records: 41,
        forked: Vec::new(),
        witnesses: 2,
        witnessed_records: 2,
    }
}

#[gpui_kit::test]
fn an_admin_makes_a_department_and_members_share_just_with_it(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 3200.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "departments");
        assert!(window.find("groups-departments").visible());
        window.click(("groups-department-person", 0usize), cx);
        window.click("groups-department-name", cx);
        window.input("Legal & HR", cx);
        window.click("groups-department-save", cx);
    })
    .expect("window open");
    settle(cx);
    let sent = drain(&commands);
    let saved = sent.iter().find_map(|command| match command {
        Command::Group(GroupCommand::SetDepartment {
            slug,
            name,
            members,
        }) => Some((slug.as_str().to_owned(), name.clone(), members.len())),
        _ => None,
    });
    assert_eq!(saved, Some(("legal-hr".into(), "Legal & HR".into(), 1)));

    // Once Mum is in Legal, she can share just with it.
    let mut roster = family();
    let slug = sovra_core::swarm::department::DepartmentId::new("legal").expect("valid");
    let id = sovra_core::group::department_ref(&roster.group, &slug);
    let me = roster.owner_of(&MUM).expect("Mum").person;
    roster.departments.insert(
        id,
        sovra_core::group::GroupDepartment {
            slug,
            name: "Legal".into(),
            members: [me].into(),
            ever: [me].into(),
        },
    );
    group_event(&events, GroupEvent::Changed(roster));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("groups-department", 0usize)).visible());
        page(window, cx, "notes");
        window.click(("groups-share-department", 0usize), cx);
        window.click("groups-share-input", cx);
        window.input("The Jones contract renews in June", cx);
        window.click("groups-share", cx);
    })
    .expect("window open");
    settle(cx);
    let sent = drain(&commands);
    assert!(
        sent.contains(&Command::Group(GroupCommand::ShareInDepartment {
            department: id,
            text: "The Jones contract renews in June".into(),
            about: Vec::new(),
        }))
    );
}

#[gpui_kit::test]
fn the_owner_sees_this_computers_checked_history(cx: &mut TestAppContext) {
    let (window, shell, _commands, events) = open(cx, 1280., 3200.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(&events, GroupEvent::Audit(audit_summary()));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "history");
        assert!(window.find("groups-audit").visible());
        assert!(window.find("groups-audit-headline").visible());
        assert!(window.find(("groups-audit-line", 1usize)).visible());
        assert!(window.find("groups-audit-fleet").visible());
        assert!(window.find("groups-audit-witnesses").visible());
    })
    .expect("window open");
}

pub(crate) fn dads_list() -> SharedArtifact {
    SharedArtifact {
        id: OpHash([8; 32]),
        title: "Shopping list".into(),
        kind: ArtifactKind::Checklist,
        language: String::new(),
        content: "- milk\n- eggs".into(),
        author: DAD,
        person: Some(PersonId([20; 32])),
        shared_by: "Dad".into(),
        computer: "Dad's desktop".into(),
        shared_at: Timestamp(4),
        replaces: Vec::new(),
        status: DetailStatus::Current,
        from_former_member: false,
        origin: "art-dad".into(),
        space: sovra_core::group::Space::Group,
    }
}

fn mums_letter() -> Artifact {
    Artifact::from_draft(
        "art-letter".into(),
        ArtifactDraft {
            title: "Letter to the school".into(),
            kind: ArtifactKind::Document,
            language: String::new(),
            content: "Dear Ms Smith,".into(),
            source: sovra_core::artifacts::ArtifactSource::default(),
        },
        Timestamp(5),
    )
}

fn in_group_with_artifacts(events: &async_channel::Sender<Event>) {
    group_event(
        events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(events, GroupEvent::Artifacts(vec![dads_list()]));
    events
        .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![mums_letter()])))
        .expect("headless test fixture is available");
}

#[gpui_kit::test]
fn artifacts_can_be_shared_with_the_group_and_shared_ones_kept(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 1600.);
    in_group_with_artifacts(&events);
    settle(cx);
    drain(&commands);

    // Dad's shared list shows under "Shared in Family"; Mum keeps a copy.
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
        window.render_frame(cx);
        assert!(window.find("shared-artifacts").visible());
        window.click(("shared-artifact-open", 0usize), cx);
    })
    .expect("window open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("shared-artifact-detail").visible());
        assert!(
            window.find("shared-artifact-withdraw").visible(),
            "Dad or an admin may stop sharing, and Mum is an admin"
        );
        window.click("shared-artifact-keep", cx);
    })
    .expect("window open");
    let sent = drain(&commands);
    let kept = sent.iter().find_map(|command| match command {
        Command::Artifacts(ArtifactCommand::Save(draft)) => Some(draft.clone()),
        _ => None,
    });
    let kept = kept.expect("Keep a copy saves to the library");
    assert_eq!(kept.title, "Shopping list");
    assert_eq!(kept.source.author, "Dad");
    assert_eq!(kept.source.shared_from, OpHash([8; 32]).to_hex());

    // Mum's own letter offers "Share with Family" and sends it with its library id.
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.open_artifact("art-letter", cx));
        window.render_frame(cx);
        window.click("artifact-share-group", cx);
    })
    .expect("window open");
    settle(cx);
    let sent = drain(&commands);
    assert!(sent.iter().any(|command| matches!(
        command,
        Command::Group(GroupCommand::ShareArtifact {
            local_id,
            new_version_of: None,
            ..
        }) if local_id == "art-letter"
    )));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("artifact-share-feedback").visible());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn shared_artifacts_fit_the_minimum_window_a_wide_window_and_double_text(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let (window, shell, _commands, events) = open(cx, width, height);
        in_group_with_artifacts(&events);
        settle(cx);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
            window.render_frame(cx);
            let page = window.find("sovra-artifacts-view").bounds();
            let shared = window.find("shared-artifacts").bounds();
            assert!(
                shared.size.width <= page.size.width + px(1.),
                "{width}x{height}@{scale}: shared artifacts overflow the page"
            );
            assert!(shared.origin.x >= page.origin.x - px(1.));
        })
        .expect("window open");
    }
}

#[gpui_kit::test]
fn group_members_can_ask_each_others_memories_with_consent_and_a_log(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 3200.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(
        &events,
        GroupEvent::Federated {
            settings: FederatedSettings::default(),
            recent: vec![AskRecord {
                asked_by: "Dad".into(),
                computer: "Dad's desktop".into(),
                question: "when is bin day".into(),
                answered: 1,
                at: Timestamp(5),
            }],
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "ask");
        assert!(window.find("groups-federated").visible());
        assert!(
            window.find(("groups-asked", 0usize)).visible(),
            "the owner sees who asked"
        );
        window.click("groups-federated-answer", cx);
        window.click("groups-ask-input", cx);
        window.input("who is our dentist", cx);
        window.render_frame(cx);
        window.click("groups-ask", cx);
    })
    .expect("window open");
    settle(cx);
    let sent = drain(&commands);
    assert!(sent.contains(&Command::Group(GroupCommand::SetFederated(
        FederatedSettings {
            answer: true,
            ask: false,
        }
    ))));
    assert!(sent.contains(&Command::Group(GroupCommand::AskGroup {
        question: "who is our dentist".into()
    })));

    group_event(
        &events,
        GroupEvent::Answers {
            question: "who is our dentist".into(),
            answers: vec![GroupAnswer {
                statement: "Dad's dentist is Dr Shah".into(),
                from: "Dad".into(),
                computer: "Dad's desktop".into(),
                recorded_at: Timestamp(3),
            }],
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("groups-answer", 0usize)).visible());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn a_detail_can_go_to_just_one_person_and_private_ones_say_so(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    let mut private = dads_detail();
    private.space = sovra_core::group::Space::pair(PersonId([10; 32]), PersonId([20; 32]));
    group_event(&events, GroupEvent::Knowledge(vec![private]));
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        let tag = window.find(("groups-detail-space", 0usize));
        assert!(tag.visible());
        assert_eq!(tag.label(), Some("Just you and Dad"));
        window.click(("groups-share-just", 0usize), cx);
        window.click("groups-share-input", cx);
        window.input("A private note", cx);
        window.render_frame(cx);
        window.click("groups-share", cx);
    })
    .expect("window open");
    settle(cx);
    let sent = drain(&commands);
    assert!(sent.iter().any(|command| matches!(
        command,
        Command::Group(GroupCommand::Share { with: Some(person), .. }) if *person == PersonId([20; 32])
    )));
}

#[gpui_kit::test]
fn same_room_codes_show_digits_and_ask_both_people_to_compare_pictures(cx: &mut TestAppContext) {
    // The joining side: no group yet, types a code.
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: DAD,
            group: None,
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        window.click("groups-choose-join", cx);
        window.render_frame(cx);
        window.click("groups-join-way-code", cx);
        window.render_frame(cx);
        window.click("groups-join-code", cx);
        window.input("123 456", cx);
        window.click("groups-join-code-button", cx);
    })
    .expect("window open");
    settle(cx);
    let sent = drain(&commands);
    assert!(sent.iter().any(|command| matches!(
        command,
        Command::Group(GroupCommand::JoinWithCode { code, .. }) if code == "123 456"
    )));

    let pictures = sovra_core::group::short_auth_string(b"transcript", &MUM, &DAD);
    group_event(
        &events,
        GroupEvent::Pairing(sovra_core::group::PairingStep::PeerConnected),
    );
    group_event(
        &events,
        GroupEvent::Pairing(sovra_core::group::PairingStep::CodeReady(pictures.clone())),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("groups-picture-check").visible());
        assert_eq!(
            window.find("groups-pictures").label(),
            Some(pictures.spoken().as_str()),
            "the pictures are read aloud by name"
        );
        window.click("groups-pictures-match", cx);
    })
    .expect("window open");
    settle(cx);
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::ConfirmCode { matches: true }))
    );

    // The inviting side shows its code.
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(
        &events,
        GroupEvent::ShortCodeReady {
            code: "654 321".into(),
            expires_at: Timestamp(i64::MAX / 2),
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("groups-short-code").label(), Some("654 321"));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn a_shared_helper_or_schedule_becomes_your_own_copy_when_you_choose(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 3200.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    let template = |n: u8, template| sovra_core::group::SharedTemplate {
        id: OpHash([n; 32]),
        template,
        author: DAD,
        person: Some(PersonId([20; 32])),
        shared_by: "Dad".into(),
        computer: "Dad's desktop".into(),
        shared_at: Timestamp(i64::from(n)),
        replaces: Vec::new(),
        status: DetailStatus::Current,
        from_former_member: false,
        space: sovra_core::group::Space::Group,
    };
    group_event(
        &events,
        GroupEvent::Templates(vec![
            template(
                31,
                sovra_core::group::Template::Helper {
                    name: "Gardener".into(),
                    icon: "🌱".into(),
                    role: "Garden helper".into(),
                    tagline: "Knows our garden".into(),
                    instructions: "Water the roses on Sundays.".into(),
                    expertise: Vec::new(),
                    personality: Some(Box::new(sovra_core::teams::HelperPersonality {
                        voice: sovra_core::teams::HelperVoice::default(),
                        decides: String::new(),
                        lens: "Soil and seasons.".into(),
                        knows: Vec::new(),
                        defers: vec!["the accounts".into()],
                        argues: false,
                        plays_along: true,
                        moderates_only: false,
                    })),
                },
            ),
            template(
                30,
                sovra_core::group::Template::Schedule {
                    name: "Bin reminder".into(),
                    cadence: "every Monday at 7pm".into(),
                    prompt: "Remind us to put the bins out.".into(),
                },
            ),
        ]),
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "helpers");
        assert!(
            window.find(("groups-template-words", 0usize)).visible(),
            "read before use"
        );
        window.click(("groups-template-use", 0usize), cx);
        window.click(("groups-template-use", 1usize), cx);
    })
    .expect("window open");
    settle(cx);
    let sent = drain(&commands);
    assert!(sent.iter().any(|command| matches!(
        command,
        Command::Teams(sovra_core::teams::TeamCommand::SaveMember(member))
            if member.name == "Gardener"
                && member.id.starts_with("shared-")
                && !member.builtin
                && member
                    .personality
                    .as_ref()
                    .is_some_and(|profile| profile.lens == "Soil and seasons.")
    )));
    assert!(sent.iter().any(|command| matches!(
        command,
        Command::Schedule(sovra_core::ScheduleCommand::Create { name, send: None, .. })
            if name == "Bin reminder"
    )));
}

#[gpui_kit::test]
fn your_own_helper_can_be_shared_from_the_team_page(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    events
        .send_blocking(Event::Teams(sovra_core::teams::TeamEvent::Loaded {
            members: vec![sovra_core::teams::TeamMember {
                id: "gardener".into(),
                name: "Gardener".into(),
                icon: "🌱".into(),
                role: "Garden helper".into(),
                tagline: "Knows our garden".into(),
                instructions: "Water the roses on Sundays.".into(),
                expertise: Vec::new(),
                conductor: false,
                active: true,
                builtin: false,
                personality: Some(Box::new(sovra_core::teams::HelperPersonality {
                    voice: sovra_core::teams::HelperVoice {
                        tone: "Speaks softly about soil.".into(),
                        cadence: String::new(),
                        openings: Vec::new(),
                        phrases: Vec::new(),
                        avoids: Vec::new(),
                    },
                    decides: "Checks the season first.".into(),
                    lens: "Soil and seasons.".into(),
                    knows: vec!["roses".into()],
                    defers: vec!["the accounts".into()],
                    argues: false,
                    plays_along: true,
                    moderates_only: false,
                })),
            }],
        }))
        .expect("headless test fixture is available");
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Team, cx));
        window.render_frame(cx);
        window.click(("team-member", 0usize), cx);
        window.click(("team-member-share", 0usize), cx);
    })
    .expect("window open");
    settle(cx);
    assert!(drain(&commands).iter().any(|command| matches!(
        command,
        Command::Group(GroupCommand::ShareTemplate {
            template: sovra_core::group::Template::Helper { name, personality, .. },
            with: None,
        }) if name == "Gardener"
            && personality
                .as_ref()
                .is_some_and(|profile| profile.lens == "Soil and seasons.")
    )));
}

#[gpui_kit::test]
fn a_shared_skill_is_kept_without_tools_until_you_grant_them(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(
        &events,
        GroupEvent::Templates(vec![sovra_core::group::SharedTemplate {
            id: OpHash([40; 32]),
            template: sovra_core::group::Template::Skill {
                name: "Plan a weekly menu".into(),
                description: "Makes a week of dinners from what is in the fridge.".into(),
                instructions: "Ask what is in the fridge, then plan seven dinners.".into(),
            },
            author: DAD,
            person: Some(PersonId([20; 32])),
            shared_by: "Dad".into(),
            computer: "Dad's desktop".into(),
            shared_at: Timestamp(5),
            replaces: Vec::new(),
            status: DetailStatus::Current,
            from_former_member: false,
            space: sovra_core::group::Space::Group,
        }]),
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "helpers");
        window.click(("groups-template-use", 0usize), cx);
    })
    .expect("window open");
    settle(cx);
    assert!(drain(&commands).iter().any(|command| matches!(
        command,
        Command::Skills(sovra_core::skills::SkillCommand::Save(skill))
            if skill.title == "Plan a weekly menu"
                && skill.tools.is_empty()
                && !skill.auto_apply
                && !skill.builtin
    )));
}

#[gpui_kit::test]
fn this_computers_ai_can_be_offered_to_the_group_and_its_jobs_are_listed(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 3600.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(
        &events,
        GroupEvent::Work {
            settings: sovra_core::group::WorkSettings::default(),
            recent: vec![sovra_core::group::WorkRecord {
                asked_by: "Dad".into(),
                computer: "Old laptop".into(),
                at: Timestamp(1),
                answered: true,
            }],
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "borrow-ai");
        assert_eq!(
            window.find(("groups-work-job", 0usize)).label(),
            Some("Dad (Old laptop) · answered")
        );
        window.click("groups-work-help", cx);
    })
    .expect("window open");
    settle(cx);
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::SetWork(
            sovra_core::group::WorkSettings {
                help_others: true,
                use_group: false,
            }
        )))
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.click("groups-training-help", cx);
    })
    .expect("window open");
    settle(cx);
    assert_eq!(
        drain(&commands),
        vec![Command::Group(GroupCommand::SetTrainingHelp(true))]
    );
    group_event(&events, GroupEvent::TrainingHelp(true));
    settle(cx);
    cx.update_window(window.into(), |_, window, _| {
        assert_eq!(
            window.find("groups-training-help").label(),
            Some("Help the group train: on. Turn off")
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn member_invite_copies_only_after_confirmation_and_recovers_from_errors(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "invite");
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("keep me".into()));
        window.click("groups-invite-name", cx);
        window.input("Sam", cx);
        window.render_frame(cx);
        window.click("groups-invite-member", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("keep me".into())
        );
        window.render_frame(cx);
        assert_eq!(window.find("groups-invite-member").disabled(), Some(true));
    })
    .expect("window");
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::InvitePerson {
            name: "Sam".into(),
            role: Role::Member
        }))
    );
    group_event(&events, GroupEvent::Problem(GroupProblem::Unreachable));
    settle(cx);
    group_event(
        &events,
        GroupEvent::InviteReady {
            link: "sovra://join/unrequested".into(),
            expires_at: Timestamp(i64::MAX / 2),
            qr: Vec::new(),
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find("groups-invite-member").disabled(), Some(true));
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("keep me".into())
        );
        window.click("groups-invite-member", cx);
    })
    .expect("retry");
    group_event(
        &events,
        GroupEvent::InviteReady {
            link: "sovra://join/confirmed".into(),
            expires_at: Timestamp(i64::MAX / 2),
            qr: Vec::new(),
        },
    );
    settle(cx);
    cx.update(|cx| {
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("sovra://join/confirmed".into())
        );
    });
}

#[gpui_kit::test]
fn leaving_asks_twice_and_getting_started_opens_the_right_page(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        // Nothing shared yet and Dad is not an admin: both are still to do.
        assert!(window.try_find("groups-first-steps").is_none());
        press(window, cx, "groups-explain");
        assert!(window.find("groups-first-steps").visible());
        assert_eq!(
            window.find(("groups-step", 2usize)).label(),
            Some("Share your first note: to do")
        );
        window.click(("groups-step-do", 3usize), cx);
        window.render_frame(cx);
        assert!(
            window.find("groups-pane-people").visible(),
            "Make a second admin opens People"
        );
        assert!(window.try_find("groups-intro").is_none());
        window.click("groups-leave-ask", cx);
        window.render_frame(cx);
        assert!(window.find("groups-leave-confirm").visible());
    })
    .expect("window open");
    assert!(
        !drain(&commands).contains(&Command::Group(GroupCommand::Leave)),
        "one click never leaves the group"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.click("groups-leave", cx);
    })
    .expect("window open");
    assert!(drain(&commands).contains(&Command::Group(GroupCommand::Leave)));
}

#[gpui_kit::test]
fn settings_points_to_the_groups_tab(cx: &mut TestAppContext) {
    let (window, shell, _commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: None,
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Settings, cx));
        window.render_frame(cx);
        assert!(
            window.try_find("groups-choose").is_none(),
            "Groups is no longer squeezed into Settings"
        );
        window.click("settings-open-groups", cx);
    })
    .expect("window open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Groups);
        assert!(window.find("groups-choose").visible());
    })
    .expect("window open");
}

/// Mum's new group before anyone else joins.
fn just_mum() -> GroupState {
    let nonce = [9; 16];
    let group = GroupId::derive(&MUM, &nonce);
    let genesis = UnsignedOp {
        group,
        author: MUM,
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(1),
        body: MembershipBody::Genesis {
            name: "Family".into(),
            nonce,
            founder: PersonId([10; 32]),
            founder_name: "Mum".into(),
            device_name: "Mum's laptop".into(),
        },
    };
    fold(group, &[genesis.sign(Signature([0; 64]))], &AcceptAll)
}

#[gpui_kit::test]
fn an_admin_alone_in_a_new_group_starts_on_invite_someone(cx: &mut TestAppContext) {
    let (window, shell, _commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(just_mum()),
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert!(
            window.find("groups-pane-invite").visible(),
            "nobody to share with yet, so inviting comes first"
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn the_page_keeps_it_simple_and_asks_before_deleting(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    let mut mine = dads_detail();
    mine.author = MUM;
    mine.person = Some(PersonId([10; 32]));
    group_event(&events, GroupEvent::Knowledge(vec![mine]));
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        // Only the everyday pages are offered until "More…" is pressed.
        assert!(window.find("groups-page-notes").visible());
        assert!(window.try_find("groups-page-history").is_none());
        press(window, cx, "groups-more-pages");
        assert!(window.find("groups-page-history").visible());
        // Deleting a note for everyone asks first.
        page(window, cx, "notes");
        window.click(("groups-erase", 0usize), cx);
        window.render_frame(cx);
        assert!(window.find(("groups-erase-yes", 0usize)).visible());
    })
    .expect("window open");
    assert!(
        !drain(&commands)
            .iter()
            .any(|command| matches!(command, Command::Group(GroupCommand::Erase { .. }))),
        "one click never erases"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.click(("groups-erase-yes", 0usize), cx);
    })
    .expect("window open");
    assert!(
        drain(&commands)
            .iter()
            .any(|command| matches!(command, Command::Group(GroupCommand::Erase { .. })))
    );

    // A new invite link sits above the form, with the warning in plain sight.
    group_event(
        &events,
        GroupEvent::InviteReady {
            link: "sovra://join/example".into(),
            expires_at: Timestamp(i64::MAX / 2),
            qr: Vec::new(),
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let card = window.find("groups-invite-card").bounds();
        let form = window.find("groups-invite-name").bounds();
        assert!(card.bottom() <= form.top(), "the result comes first");
        assert!(window.find("groups-invite-warning").visible());
        assert!(
            window.try_find("groups-invite-computer").is_none(),
            "extra ways to invite wait behind a toggle"
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn failed_note_shares_keep_the_draft_and_success_does_not_erase_newer_words(
    cx: &mut TestAppContext,
) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    let mut old = dads_detail();
    old.author = MUM;
    old.text = "Keep my words".into();
    group_event(&events, GroupEvent::Knowledge(vec![old.clone()]));
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert_eq!(window.find("groups-share").disabled(), Some(true));
        window.click("groups-share-input", cx);
        window.input("Keep my words", cx);
        window.render_frame(cx);
        window.click("groups-share", cx);
        window.render_frame(cx);
        assert_eq!(window.find("groups-share").disabled(), Some(true));
    })
    .expect("window open");
    settle(cx);
    drain(&commands);
    // A snapshot of an already shared identical note is not this submission's success.
    group_event(&events, GroupEvent::Knowledge(vec![old]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("groups-share-status")
                .label()
                .is_some_and(|label| label.starts_with("Sharing"))
        );
    })
    .expect("window open");
    group_event(
        &events,
        GroupEvent::Problem(GroupProblem::Other("Couldn't save. Try again.".into())),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find("groups-share").disabled(), Some(true));
        window.click("groups-share", cx);
    })
    .expect("window open");
    settle(cx);
    assert!(drain(&commands).iter().any(|command| matches!(command,
        Command::Group(GroupCommand::Share { text, .. }) if text == "Keep my words"
    )));
    // A matching local share confirms only the submitted words, not later edits.
    cx.update_window(window.into(), |_, window, cx| {
        window.click("groups-share-input", cx);
        window.input(" and these newer words", cx);
    })
    .expect("window open");
    let mut shared = dads_detail();
    shared.author = MUM;
    shared.id = OpHash([8; 32]);
    shared.text = "Keep my words".into();
    group_event(&events, GroupEvent::Knowledge(vec![shared]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find("groups-share").disabled(), Some(true));
        window.click("groups-share", cx);
    })
    .expect("window open");
    settle(cx);
    assert!(drain(&commands).iter().any(|command| matches!(command,
        Command::Group(GroupCommand::Share { text, .. }) if text == "Keep my words and these newer words"
    )));
    let mut newest = dads_detail();
    newest.author = MUM;
    newest.id = OpHash([9; 32]);
    newest.text = "Keep my words and these newer words".into();
    group_event(&events, GroupEvent::Knowledge(vec![newest]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("groups-share").disabled(), Some(true));
        assert!(
            window
                .find("groups-share-status")
                .label()
                .is_some_and(|label| label.starts_with("Shared."))
        );
        window.click("groups-new-note", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-share").disabled(),
            Some(true),
            "next note starts empty"
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn artifact_sharing_and_keeping_wait_for_confirmation_and_allow_retry(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 1600.);
    in_group_with_artifacts(&events);
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.open_artifact("art-letter", cx));
        window.render_frame(cx);
        window.click("artifact-share-group", cx);
        window.render_frame(cx);
        assert_eq!(window.find("artifact-share-group").disabled(), Some(true));
        assert!(
            window
                .find("artifact-share-feedback")
                .label()
                .is_some_and(|s| s.starts_with("Sharing"))
        );
    })
    .expect("window open");
    group_event(&events, GroupEvent::Artifacts(vec![dads_list()]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("artifact-share-group").disabled(),
            Some(true),
            "unrelated snapshots do not confirm the share"
        );
    })
    .expect("window open");
    group_event(
        &events,
        GroupEvent::Problem(GroupProblem::Other("Disk full".into())),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find("artifact-share-group").disabled(), Some(true));
        assert!(
            window
                .find("artifact-share-feedback")
                .label()
                .is_some_and(|s| s.contains("Disk full"))
        );
        window.click("artifact-share-group", cx);
    })
    .expect("window open");
    let mut shared = dads_list();
    let letter = mums_letter();
    shared.id = OpHash([9; 32]);
    shared.author = MUM;
    shared.origin = letter.id;
    shared.title = letter.title;
    shared.kind = letter.kind;
    shared.language = letter.language;
    shared.content = letter.content.into();
    group_event(&events, GroupEvent::Artifacts(vec![dads_list(), shared]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("artifact-share-feedback")
                .label()
                .is_some_and(|s| s.starts_with("Shared with Family"))
        );
        window.click("artifact-back", cx);
        window.render_frame(cx);
        window.click(("shared-artifact-open", 0usize), cx);
        window.render_frame(cx);
        window.click("shared-artifact-keep", cx);
        window.render_frame(cx);
        assert_eq!(window.find("shared-artifact-keep").disabled(), Some(true));
        assert!(
            window
                .find("artifact-share-feedback")
                .label()
                .is_some_and(|s| s.starts_with("Saving"))
        );
    })
    .expect("window open");
    settle(cx);
    let draft = drain(&commands)
        .into_iter()
        .find_map(|command| match command {
            Command::Artifacts(ArtifactCommand::Save(draft)) => Some(draft),
            _ => None,
        })
        .expect("copy requested");
    events
        .send_blocking(Event::Artifacts(ArtifactEvent::Error("Disk full".into())))
        .expect("fixture open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find("shared-artifact-keep").disabled(), Some(true));
        window.click("shared-artifact-keep", cx);
    })
    .expect("window open");
    events
        .send_blocking(Event::Artifacts(ArtifactEvent::Saved(Box::new(
            Artifact::from_draft("kept-test".into(), draft, Timestamp(10)),
        ))))
        .expect("fixture open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("shared-artifact-open-copy").visible());
        assert!(
            window
                .find("artifact-share-feedback")
                .label()
                .is_some_and(|s| s.starts_with("Kept a copy"))
        );
    })
    .expect("window open");
    cx.update_window(window.into(), |_, window, cx| {
        window.click("shared-artifact-withdraw", cx);
        window.render_frame(cx);
        window.click("shared-artifact-withdraw", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("shared-artifact-withdraw").disabled(),
            Some(true)
        );
        assert!(
            window
                .find("artifact-share-feedback")
                .label()
                .is_some_and(|s| s.starts_with("Stopping sharing"))
        );
    })
    .expect("window open");
    group_event(
        &events,
        GroupEvent::Problem(GroupProblem::Other("Couldn't save withdrawal".into())),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(
            window.find("shared-artifact-withdraw").disabled(),
            Some(true)
        );
        window.click("shared-artifact-withdraw", cx);
        window.render_frame(cx);
        window.click("shared-artifact-withdraw", cx);
    })
    .expect("window open");
    let mut withdrawn = dads_list();
    withdrawn.status = DetailStatus::Withdrawn;
    group_event(&events, GroupEvent::Artifacts(vec![withdrawn]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("artifact-share-feedback")
                .label()
                .is_some_and(|s| s.starts_with("Stopped sharing."))
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn changes_to_a_private_artifact_confirm_in_the_original_audience(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 1600.);
    in_group_with_artifacts(&events);
    let mut private = dads_list();
    private.space = sovra_core::group::Space::pair(PersonId([10; 32]), PersonId([20; 32]));
    group_event(&events, GroupEvent::Artifacts(vec![private.clone()]));
    let mut local = mums_letter();
    local.source.shared_from = private.id.to_hex();
    events
        .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![local.clone()])))
        .expect("fixture open");
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.open_artifact("art-letter", cx));
        window.render_frame(cx);
        window.click("artifact-share-group", cx);
    })
    .expect("window open");
    settle(cx);
    assert!(drain(&commands).iter().any(|command| matches!(command,
        Command::Group(GroupCommand::ShareArtifact { new_version_of: Some(id), .. }) if *id == private.id
    )));
    let mut changed = private;
    changed.id = OpHash([9; 32]);
    changed.author = MUM;
    changed.origin = local.id;
    changed.title = local.title;
    changed.kind = local.kind;
    changed.language = local.language;
    changed.content = local.content.into();
    group_event(&events, GroupEvent::Artifacts(vec![changed]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("artifact-share-feedback")
                .label()
                .is_some_and(|s| s.starts_with("Shared changes with the original audience."))
        );
    })
    .expect("window open");
}

// ---- groups across the internet --------------------------------------------

fn right_now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_millis();
    Timestamp(i64::try_from(millis).expect("fits"))
}

/// A real link from Mum inviting Dad, good for three days.
fn dads_link() -> String {
    sovra_core::group::JoinLink::new(
        family().group,
        "Family".into(),
        MUM,
        "Mum".into(),
        sovra_core::group::InviteKind::Person {
            name: "Dad".into(),
            role: Role::Member,
        },
        [5; 16],
        Timestamp(right_now().0 + 3 * 24 * 60 * 60 * 1000),
        Some("https://relay.example".into()),
        Vec::new(),
    )
    .encode()
}

fn waiting_for_mum() -> sovra_core::group::JoinWaiting {
    sovra_core::group::JoinWaiting {
        group_name: "Family".into(),
        inviter_name: "Mum".into(),
        tries: 2,
        backups: 0,
    }
}

fn offline() -> GroupEvent {
    GroupEvent::Network(sovra_core::group::GroupNetwork {
        reach: sovra_core::group::Reachability::Offline,
        ..sovra_core::group::GroupNetwork::default()
    })
}

#[gpui_kit::test]
fn a_link_that_is_not_an_invite_says_so_before_anyone_presses_join(cx: &mut TestAppContext) {
    let (window, shell, _commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: DAD,
            group: None,
        },
    );
    group_event(&events, offline());
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        window.click("groups-choose-join", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("groups-join-preview").is_none(),
            "nothing to say about an empty box"
        );
        assert!(
            window.find("groups-join-reach").visible(),
            "a computer with no internet says so where joining happens"
        );
        window.click("groups-join-link", cx);
        window.input("https://example.com/not-an-invite", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-join-preview").label(),
            Some(sovra_core::group::LinkError::NotALink.advice())
        );
        assert_eq!(window.find("groups-join-button").disabled(), Some(true));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn a_pasted_link_is_explained_and_joining_keeps_trying_until_stopped(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: DAD,
            group: None,
        },
    );
    settle(cx);
    drain(&commands);
    let link = dads_link();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        window.click("groups-choose-join", cx);
        window.render_frame(cx);
        assert!(window.try_find("groups-join-reach").is_none());
        window.click("groups-join-link", cx);
        window.input(&link, cx);
        window.render_frame(cx);
        let said = window
            .find("groups-join-preview")
            .label()
            .expect("the link is explained")
            .to_owned();
        assert!(
            said.starts_with("This is an invite to “Family” from Mum. You'll join as Dad."),
            "{said}"
        );
        assert_ne!(window.find("groups-join-button").disabled(), Some(true));
        window.click("groups-join-button", cx);
    })
    .expect("window open");
    assert!(drain(&commands).iter().any(|command| matches!(
        command,
        Command::Group(GroupCommand::Join { link: sent, .. }) if *sent == link
    )));

    // Mum's computer is switched off: the page says so and keeps trying.
    group_event(
        &events,
        GroupEvent::Pairing(sovra_core::group::PairingStep::PeerConnected),
    );
    group_event(&events, GroupEvent::JoinWaiting(Some(waiting_for_mum())));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-join-waiting").label(),
            Some(waiting_for_mum().message().as_str())
        );
        assert_eq!(
            window.find("groups-join-button").disabled(),
            Some(true),
            "one join at a time"
        );
        press(window, cx, "groups-join-stop");
    })
    .expect("window open");
    assert!(drain(&commands).contains(&Command::Group(GroupCommand::CancelPairing)));
    group_event(
        &events,
        GroupEvent::Pairing(sovra_core::group::PairingStep::Cancel),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("groups-join-waiting").is_none());
        assert_ne!(window.find("groups-join-button").disabled(), Some(true));
    })
    .expect("window open");
}

fn grans_invite() -> sovra_core::group::PendingInvite {
    sovra_core::group::PendingInvite {
        id: sovra_core::group::InviteId([6; 32]),
        kind: sovra_core::group::InviteKind::Person {
            name: "Gran".into(),
            role: Role::Member,
        },
        expires_at: Timestamp(right_now().0 + 3 * 24 * 60 * 60 * 1000),
    }
}

fn connected(checking: bool) -> GroupEvent {
    GroupEvent::Network(sovra_core::group::GroupNetwork {
        reach: sovra_core::group::Reachability::Anywhere,
        routes: std::collections::BTreeMap::from([(DAD, sovra_core::group::Route::Direct)]),
        checked_at: Some(right_now()),
        checking,
    })
}

#[gpui_kit::test]
fn the_group_says_how_it_is_connected_and_lists_invites_still_waiting(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(
        &events,
        GroupEvent::Presence(std::collections::BTreeMap::from([(DAD, right_now())])),
    );
    group_event(&events, connected(false));
    group_event(&events, GroupEvent::Invites(vec![grans_invite()]));
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-connection").label(),
            Some("Works anywhere with internet. The other computer is online now.")
        );
        window.click("groups-check-now", cx);
        page(window, cx, "people");
        assert_eq!(
            window.find(("groups-computer", 100usize)).label(),
            Some("💻 Dad's desktop · Online now · direct connection")
        );
        page(window, cx, "invite");
        assert_eq!(
            window.find(("groups-pending-invite", 0usize)).label(),
            Some("Gran · works for 3 days more")
        );
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("keep me".into()));
        window.click(("groups-pending-invite-show", 0usize), cx);
    })
    .expect("window open");
    let sent = drain(&commands);
    assert!(sent.contains(&Command::Group(GroupCommand::CheckNow)));
    assert!(sent.contains(&Command::Group(GroupCommand::ShowInvite {
        id: grans_invite().id
    })));

    // The link comes back and is copied, because the person asked for it.
    group_event(
        &events,
        GroupEvent::InviteReady {
            link: "sovra://join/grans".into(),
            expires_at: grans_invite().expires_at,
            qr: Vec::new(),
        },
    );
    group_event(&events, connected(true));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("sovra://join/grans".into())
        );
        assert!(
            window.try_find("groups-pane-how").is_none(),
            "the link's own steps replace the general ones, so it is not pushed down"
        );
        assert_eq!(
            window.find("groups-check-now").disabled(),
            Some(true),
            "no second check while one is running"
        );
        window.click(("groups-pending-invite-cancel", 0usize), cx);
    })
    .expect("window open");
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::CancelInvite {
            id: grans_invite().id
        }))
    );
    group_event(&events, GroupEvent::Invites(Vec::new()));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("groups-pending-invites").is_none());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn joining_and_connection_status_fit_the_minimum_window_a_wide_window_and_double_text(
    cx: &mut TestAppContext,
) {
    fn inside_column(window: &gpui_kit::Window, ids: &[&'static str], what: &str) {
        let column = window.find("groups-column").bounds();
        for id in ids {
            let bounds = window.find(*id).bounds();
            assert!(
                bounds.size.width <= column.size.width + px(1.),
                "{what}: {id} is wider than the groups column"
            );
            assert!(
                bounds.origin.x >= column.origin.x - px(1.),
                "{what}: {id} starts outside the groups column"
            );
        }
    }
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let what = format!("{width}x{height}@{scale}");
            // Joining from far away.
            let (window, shell, _commands, events) = open(cx, width, height);
            group_event(
                &events,
                GroupEvent::Loaded {
                    this_computer: DAD,
                    group: None,
                },
            );
            group_event(&events, offline());
            settle(cx);
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let link = dads_link();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
                window.render_frame(cx);
                press(window, cx, "groups-choose-join");
                press(window, cx, "groups-join-link");
                window.input(&link, cx);
                window.render_frame(cx);
            })
            .expect("window open");
            group_event(
                &events,
                GroupEvent::Pairing(sovra_core::group::PairingStep::PeerConnected),
            );
            group_event(&events, GroupEvent::JoinWaiting(Some(waiting_for_mum())));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                inside_column(
                    window,
                    &[
                        "groups-join-form",
                        "groups-join-preview",
                        "groups-join-reach",
                        "groups-join-waiting",
                        "groups-join-stop",
                    ],
                    &what,
                );
            })
            .expect("window open");

            // Inside a group.
            let (window, shell, _commands, events) = open(cx, width, height);
            group_event(
                &events,
                GroupEvent::Loaded {
                    this_computer: MUM,
                    group: Some(family()),
                },
            );
            group_event(&events, connected(false));
            group_event(&events, GroupEvent::Invites(vec![grans_invite()]));
            // Someone in many groups with long names.
            group_event(
                &events,
                GroupEvent::Memberships(
                    (0..7u8)
                        .map(|n| {
                            membership(
                                &format!("The {n}th neighbourhood gardening and allotment society"),
                                n,
                                40,
                                n == 0,
                            )
                        })
                        .collect(),
                ),
            );
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
                window.render_frame(cx);
                inside_column(
                    window,
                    &[
                        "groups-switcher",
                        "groups-start-another",
                        "groups-connection",
                        "groups-check-now",
                        "groups-connection-summary",
                    ],
                    &what,
                );
                press(window, cx, "groups-switch-toggle");
                for index in 0..7usize {
                    let bounds = window.find(("groups-switch", index)).bounds();
                    assert!(
                        bounds.right() <= window.find("groups-column").bounds().right() + px(1.)
                    );
                }
                press(window, cx, "groups-switch-toggle");
                page(window, cx, "people");
                inside_column(window, &["groups-roster"], &what);
                page(window, cx, "invite");
                inside_column(
                    window,
                    &["groups-pending-invites", "groups-invite-warning"],
                    &what,
                );
            })
            .expect("window open");
        }
    }
}

#[gpui_kit::test]
fn someone_joining_is_announced_once_and_can_be_dismissed(cx: &mut TestAppContext) {
    let (window, shell, _commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(just_mum()),
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert!(window.try_find("groups-notice").is_none());
    })
    .expect("window open");
    group_event(&events, GroupEvent::Changed(family()));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-notice").label(),
            Some("🎉 Dad joined the group on “Dad's desktop”.")
        );
        window.click("groups-notice-dismiss", cx);
        window.render_frame(cx);
        assert!(window.try_find("groups-notice").is_none());
    })
    .expect("window open");
}

// ---- several groups, large groups, and sharing from a chat ------------------

fn membership(name: &str, id: u8, people: usize, shown: bool) -> sovra_core::group::GroupSummary {
    sovra_core::group::GroupSummary {
        group: if id == 0 {
            family().group
        } else {
            GroupId([id; 32])
        },
        name: name.into(),
        people,
        you: "Mum".into(),
        shown,
        new: 0,
    }
}

/// Mum's group with `others` more people in it, each with one computer.
fn big_group(others: u8) -> GroupState {
    let nonce = [9; 16];
    let group = GroupId::derive(&MUM, &nonce);
    let genesis = UnsignedOp {
        group,
        author: MUM,
        seq: 1,
        prev: None,
        deps: Vec::new(),
        at: Timestamp(1),
        body: MembershipBody::Genesis {
            name: "Choir".into(),
            nonce,
            founder: PersonId([10; 32]),
            founder_name: "Mum".into(),
            device_name: "Mum's laptop".into(),
        },
    };
    let mut ops = vec![genesis.sign(Signature([0; 64]))];
    for n in 0..others {
        for body in [
            MembershipBody::AddPerson {
                person: PersonId([100 + n; 32]),
                name: format!("Singer {n:02}"),
                role: Role::Member,
            },
            MembershipBody::AddDevice {
                person: PersonId([100 + n; 32]),
                device: DeviceId([100 + n; 32]),
                name: format!("Tablet {n:02}"),
            },
        ] {
            let draft = fold(group, &ops, &AcceptAll).draft(MUM, Timestamp(2), body);
            ops.push(draft.sign(Signature([0; 64])));
        }
    }
    fold(group, &ops, &AcceptAll)
}

fn many_notes(count: u8) -> Vec<SharedDetail> {
    (0..count)
        .map(|n| {
            let mut note = dads_detail();
            note.id = OpHash([n; 32]);
            note.text = format!("Rehearsal note number {n:02}");
            note.shared_at = Timestamp(1_000 - i64::from(n));
            note
        })
        .collect()
}

#[gpui_kit::test]
fn your_groups_are_listed_and_you_can_switch_or_start_another(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Memberships(vec![
            membership("Family", 0, 2, true),
            membership("Work", 7, 12, false),
        ]),
    );
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert_eq!(window.find("groups-switcher").label(), Some("Your groups"));
        assert!(window.try_find(("groups-switch", 1usize)).is_none());
        press(window, cx, "groups-switch-toggle");
        assert_eq!(
            window.find(("groups-switch", 0usize)).label(),
            Some("Family, the group you are looking at")
        );
        assert_eq!(
            window.find(("groups-switch", 1usize)).label(),
            Some("Open the group Work")
        );
        // Pressing the group already on screen asks for nothing.
        window.click(("groups-switch", 0usize), cx);
        window.click(("groups-switch", 1usize), cx);
        window.click("groups-start-another", cx);
    })
    .expect("window open");
    assert_eq!(
        drain(&commands)
            .into_iter()
            .filter(|command| matches!(command, Command::Group(_)))
            .collect::<Vec<_>>(),
        [
            Command::Group(GroupCommand::Switch {
                group: GroupId([7; 32])
            }),
            Command::Group(GroupCommand::StartAnother),
        ]
    );

    // Starting another: the choice appears, the groups stay one press away, and
    // the first-time explanation is not repeated.
    group_event(
        &events,
        GroupEvent::Memberships(vec![
            membership("Family", 0, 2, false),
            membership("Work", 7, 12, false),
        ]),
    );
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: None,
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("groups-choose").visible());
        assert!(window.find(("groups-switch", 1usize)).visible());
        assert!(window.try_find("groups-start-another").is_none());
        assert!(window.try_find("groups-intro").is_none());
        window.click(("groups-switch", 0usize), cx);
    })
    .expect("window open");
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::Switch {
            group: family().group
        }))
    );
}

#[gpui_kit::test]
fn a_large_group_is_searchable_and_its_notes_come_a_page_at_a_time(cx: &mut TestAppContext) {
    let (window, shell, _commands, events) = open(cx, 1280., 6000.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(big_group(12)),
        },
    );
    group_event(&events, GroupEvent::Knowledge(many_notes(30)));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "people");
        assert!(window.find(("groups-person", 12usize)).visible());
        window.click("groups-find-person", cx);
        window.input("singer 07", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-find-person-count").label(),
            Some("1 of 13 people")
        );
        assert_eq!(
            (0..13usize)
                .filter(|index| window.try_find(("groups-person", *index)).is_some())
                .count(),
            1,
            "only the person found is listed"
        );

        page(window, cx, "notes");
        assert!(window.find(("groups-detail", 19usize)).visible());
        assert!(
            window.try_find(("groups-detail", 20usize)).is_none(),
            "the first page holds twenty notes"
        );
        press(window, cx, "groups-notes-more");
        assert!(window.find(("groups-detail", 29usize)).visible());
        assert!(window.try_find("groups-notes-more").is_none());
        press(window, cx, "groups-find-note");
        window.input("number 27", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-find-note-count").label(),
            Some("1 of 30 notes")
        );
        assert!(window.find(("groups-detail", 27usize)).visible());
        assert!(window.try_find(("groups-detail", 0usize)).is_none());
    })
    .expect("window open");

    // A family has no need of either box.
    let (window, shell, _commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_event(&events, GroupEvent::Knowledge(vec![dads_detail()]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert!(window.try_find("groups-find-note").is_none());
        // The form comes first. Each page has its own step-by-step help.
        assert!(window.try_find("groups-pane-how").is_none());
        press(window, cx, "groups-how-toggle");
        assert!(window.find("groups-pane-how").visible());
        press(window, cx, "groups-how-toggle");
        assert!(window.try_find("groups-pane-how").is_none());
        press(window, cx, "groups-how-toggle");
        page(window, cx, "people");
        assert!(window.try_find("groups-find-person").is_none());
        assert!(window.try_find("groups-pane-how").is_none());
    })
    .expect("window open");
}

fn reply(events: &async_channel::Sender<Event>, session: &str, text: &str) {
    for event in [
        Event::AgentResponseStarted {
            session_id: session.to_owned(),
            model: sovra_core::ResponseModel {
                route: None,
                model_id: "m".into(),
                name: "Model".into(),
                provider: "Test".into(),
            },
        },
        Event::AgentChunk {
            session_id: session.to_owned(),
            text: text.to_owned(),
        },
        Event::AgentCompleted {
            session_id: session.to_owned(),
        },
    ] {
        events.send_blocking(event).expect("fixture is available");
    }
}

#[gpui_kit::test]
fn a_chat_message_is_shared_with_a_group_in_one_press(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 1400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("Who is our plumber?", window, cx);
        });
    })
    .expect("window open");
    let session = shell.read_with(cx, |shell, _| shell.workspace().session_id.clone());
    reply(&events, &session, "Your plumber is Sam, 01234 567890.");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(("share-message", 1usize)).is_none(),
            "nothing to share with before the chat knows of a group"
        );
    })
    .expect("window open");

    // One group: the button names it and one press shares.
    group_event(
        &events,
        GroupEvent::Memberships(vec![membership("Family", 0, 2, true)]),
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("share-message", 1usize)).label(),
            Some("Share this with your group Family")
        );
        assert!(
            window.find(("share-message", 0usize)).visible(),
            "what the person wrote can be shared too"
        );
        window.click(("share-message", 1usize), cx);
    })
    .expect("window open");
    assert_eq!(
        drain(&commands)
            .into_iter()
            .filter(|command| matches!(command, Command::Group(_)))
            .collect::<Vec<_>>(),
        [Command::Group(GroupCommand::In {
            group: family().group,
            command: Box::new(GroupCommand::Share {
                text: "Your plumber is Sam, 01234 567890.".into(),
                about: Vec::new(),
                with: None,
            }),
        })]
    );
    group_event(
        &events,
        GroupEvent::Shared {
            group: family().group,
            group_name: "Family".into(),
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("share-message-done", 1usize)).label(),
            Some("Shared with Family")
        );
        assert!(window.try_find(("share-message", 1usize)).is_none());
    })
    .expect("window open");

    // Several groups: the button opens a choice. A share that fails says why.
    group_event(
        &events,
        GroupEvent::Memberships(vec![
            membership("Family", 0, 2, true),
            membership("Work", 7, 12, false),
        ]),
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("share-message-to", 1usize)).is_none());
        window.click(("share-message", 0usize), cx);
        window.render_frame(cx);
        assert_eq!(
            window.find(("share-message-to", 1usize)).label(),
            Some("Share this with Work")
        );
        window.click(("share-message-to", 1usize), cx);
    })
    .expect("window open");
    assert!(drain(&commands).contains(&Command::Group(GroupCommand::In {
        group: GroupId([7; 32]),
        command: Box::new(GroupCommand::Share {
            text: "Who is our plumber?".into(),
            about: Vec::new(),
            with: None,
        }),
    })));
    group_event(&events, GroupEvent::Problem(GroupProblem::NotAllowed));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("share-message-failed", 0usize)).label(),
            Some("Couldn't share: Only an admin can do that.")
        );
    })
    .expect("window open");
}

/// The family, with Dad's role changed to `role` by Mum.
fn family_with_dad_as(role: Role) -> GroupState {
    let (group, mut ops) = family_ops();
    let draft = fold(group, &ops, &AcceptAll).draft(
        MUM,
        Timestamp(4),
        MembershipBody::ChangeRole {
            person: PersonId([20; 32]),
            role,
        },
    );
    ops.push(draft.sign(Signature([0; 64])));
    fold(group, &ops, &AcceptAll)
}

fn in_group_as(events: &async_channel::Sender<Event>, this_computer: DeviceId, group: GroupState) {
    group_event(
        events,
        GroupEvent::Loaded {
            this_computer,
            group: Some(group),
        },
    );
    group_event(events, GroupEvent::Knowledge(vec![dads_detail()]));
    group_event(events, connected(false));
}

#[gpui_kit::test]
fn when_groups_cannot_start_the_page_says_why_and_tries_again(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(&events, GroupEvent::Unavailable(GroupProblem::NoKeychain));
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert!(window.find("groups-unavailable").visible());
        assert_eq!(
            window
                .find("groups-unavailable-why")
                .label()
                .map(str::to_owned),
            Some(GroupProblem::NoKeychain.message().to_owned()),
            "it says what is wrong instead of 'Getting your group ready…'"
        );
        window.click("groups-try-again", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-try-again").disabled(),
            Some(true),
            "one try at a time"
        );
    })
    .expect("window open");
    assert!(drain(&commands).contains(&Command::Group(GroupCommand::Load)));

    // Still not ready: the button comes back.
    group_event(&events, GroupEvent::Unavailable(GroupProblem::NoKeychain));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find("groups-try-again").disabled(), Some(true));
    })
    .expect("window open");

    // The keychain was unlocked: the group appears.
    in_group_as(&events, MUM, family());
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("groups-unavailable").is_none());
        assert!(window.find("groups-header").visible());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn an_admin_chooses_what_each_person_can_do(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    in_group_as(&events, MUM, family());
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "people");
        assert!(
            window.try_find("groups-role-choices-0").is_none(),
            "no picker on yourself"
        );
        assert!(window.find("groups-role-choices-1").visible());
        assert_eq!(
            window.find("groups-role-explained-1").label(),
            Some(sovra_core::group::role_explained(Role::Member))
        );
        press(window, cx, "groups-role-viewer-1");
    })
    .expect("window open");
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::ChangeRole {
            person: PersonId([20; 32]),
            role: Role::Viewer,
        }))
    );
    group_event(
        &events,
        GroupEvent::Changed(family_with_dad_as(Role::Viewer)),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-role-explained-1").label(),
            Some(sovra_core::group::role_explained(Role::Viewer))
        );
        page(window, cx, "invite");
        press(window, cx, "groups-invite-name");
        window.input("Babysitter", cx);
        window.render_frame(cx);
        press(window, cx, "groups-invite-role-contributor-0");
        assert_eq!(
            window.find("groups-invite-role-explained-0").label(),
            Some(sovra_core::group::role_explained(Role::Contributor))
        );
        press(window, cx, "groups-invite-member");
    })
    .expect("window open");
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::InvitePerson {
            name: "Babysitter".into(),
            role: Role::Contributor,
        }))
    );
}

#[gpui_kit::test]
fn a_shared_note_is_corrected_in_place_and_the_words_wait_until_saved(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    in_group_as(&events, MUM, family());
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        press(window, cx, ("groups-correct", 0usize).into_id());
        assert!(window.find(("groups-correct-form", 0usize)).visible());
        assert_eq!(
            window.find(("groups-correct-save", 0usize)).disabled(),
            Some(true),
            "nothing changed yet"
        );
        press(window, cx, "groups-correct-input");
        window.input(" — moved to 14 March", cx);
        window.render_frame(cx);
        press(window, cx, ("groups-correct-save", 0usize).into_id());
    })
    .expect("window open");
    let corrected = "The boiler service is booked for 12 March — moved to 14 March";
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::Correct {
            details: vec![OpHash([7; 32])],
            text: corrected.into(),
        }))
    );
    // Not saved yet: the box stays open with the words in it.
    group_event(&events, GroupEvent::Knowledge(vec![dads_detail()]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("groups-correct-form", 0usize)).visible());
    })
    .expect("window open");
    let mut fixed = dads_detail();
    fixed.id = OpHash([8; 32]);
    fixed.author = MUM;
    fixed.text = corrected.into();
    fixed.replaces = vec![OpHash([7; 32])];
    group_event(&events, GroupEvent::Knowledge(vec![fixed]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("groups-correct-form", 0usize)).is_none());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn viewers_read_only_and_are_told_so(cx: &mut TestAppContext) {
    let (window, shell, _commands, events) = open(cx, 1280., 2400.);
    in_group_as(&events, DAD, family_with_dad_as(Role::Viewer));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert!(window.find("groups-role-notice").visible());
        assert!(window.find(("groups-detail", 0usize)).visible(), "can read");
        assert!(window.try_find("groups-share-input").is_none());
        assert!(window.try_find("groups-note-list").is_none());
        press(window, cx, "groups-how-toggle");
        assert!(window.find("groups-pane-how").visible());
        assert!(window.try_find(("groups-correct", 0usize)).is_none());
        assert!(window.try_find(("groups-agree", 0usize)).is_none());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn your_own_relay_is_typed_checked_and_can_be_undone(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    in_group_as(&events, MUM, family());
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        assert!(window.try_find("groups-relay").is_none(), "tucked away");
        press(window, cx, "groups-network-details");
        press(window, cx, "groups-relay-toggle");
        assert!(
            window
                .find("groups-relay-now")
                .label()
                .is_some_and(|said| said.contains("standard relays"))
        );
        assert_eq!(window.find("groups-relay-save").disabled(), Some(true));
        press(window, cx, "groups-relay-input");
        window.input("http://relay.example.com", cx);
        window.render_frame(cx);
        assert!(window.find("groups-relay-problem").visible());
        assert_eq!(window.find("groups-relay-save").disabled(), Some(true));
    })
    .expect("window open");
    assert!(
        drain(&commands).is_empty(),
        "nothing sent for a bad address"
    );

    // Starting again with a fresh window keeps the steps simple to follow.
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    in_group_as(&events, MUM, family());
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        press(window, cx, "groups-network-details");
        press(window, cx, "groups-relay-toggle");
        press(window, cx, "groups-relay-input");
        window.input("relay.example.com", cx);
        window.render_frame(cx);
        assert!(window.try_find("groups-relay-problem").is_none());
        press(window, cx, "groups-relay-save");
    })
    .expect("window open");
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::SetRelay {
            relay: "relay.example.com".into()
        }))
    );
    group_event(
        &events,
        GroupEvent::Relay(Some("https://relay.example.com/".into())),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-relay-now").label(),
            Some("Using your own relay: https://relay.example.com/")
        );
        press(window, cx, "groups-relay-default");
    })
    .expect("window open");
    assert!(
        drain(&commands).contains(&Command::Group(GroupCommand::SetRelay {
            relay: String::new()
        }))
    );
}

#[gpui_kit::test]
fn roles_corrections_relays_and_problems_fit_every_window_and_double_text(cx: &mut TestAppContext) {
    fn inside_column(window: &gpui_kit::Window, ids: &[gpui_kit::ElementId], what: &str) {
        let column = window.find("groups-column").bounds();
        for id in ids {
            let bounds = window.find(id.clone()).bounds();
            assert!(
                bounds.size.width <= column.size.width + px(1.),
                "{what}: {id:?} is wider than the groups column"
            );
            assert!(
                bounds.origin.x >= column.origin.x - px(1.),
                "{what}: {id:?} starts outside the groups column"
            );
        }
    }
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let what = format!("{mode:?} {width}x{height}@{scale}");
            let restyle = |cx: &mut TestAppContext| {
                cx.update(|cx| {
                    Theme::change(mode, None, cx);
                    design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                });
            };

            let (window, shell, _commands, events) = open(cx, width, height);
            restyle(cx);
            group_event(&events, GroupEvent::Unavailable(GroupProblem::NoKeychain));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
                window.render_frame(cx);
                inside_column(
                    window,
                    &["groups-unavailable".into(), "groups-try-again".into()],
                    &what,
                );
            })
            .expect("window open");

            in_group_as(&events, MUM, family());
            group_event(
                &events,
                GroupEvent::Relay(Some(format!("https://{}.example.com/", "r".repeat(200)))),
            );
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                press(window, cx, ("groups-correct", 0usize).into_id());
                press(window, cx, "groups-network-details");
                press(window, cx, "groups-relay-toggle");
                inside_column(
                    window,
                    &[
                        ("groups-correct-form", 0usize).into_id(),
                        ("groups-correct-save", 0usize).into_id(),
                        "groups-relay".into(),
                        "groups-relay-now".into(),
                        "groups-relay-input".into(),
                        "groups-relay-default".into(),
                    ],
                    &what,
                );
                page(window, cx, "people");
                inside_column(
                    window,
                    &[
                        "groups-role-choices-1".into(),
                        "groups-role-admin-1".into(),
                        "groups-role-explained-1".into(),
                    ],
                    &what,
                );
                page(window, cx, "invite");
                inside_column(
                    window,
                    &[
                        "groups-invite-role-choices-0".into(),
                        "groups-invite-role-contributor-0".into(),
                    ],
                    &what,
                );
            })
            .expect("window open");

            let (window, shell, _commands, events) = open(cx, width, height);
            restyle(cx);
            in_group_as(&events, DAD, family_with_dad_as(Role::Contributor));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
                window.render_frame(cx);
                inside_column(window, &["groups-role-notice".into()], &what);
            })
            .expect("window open");
        }
    }
}

trait IntoId {
    fn into_id(self) -> gpui_kit::ElementId;
}

impl IntoId for (&'static str, usize) {
    fn into_id(self) -> gpui_kit::ElementId {
        self.into()
    }
}

#[gpui_kit::test]
fn pressing_start_the_group_twice_starts_one_group(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: None,
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        window.click("groups-choose-start", cx);
        window.render_frame(cx);
        // Two presses land before the runtime has said the group exists.
        window.click("groups-create", cx);
        window.click("groups-create", cx);
        window.render_frame(cx);
        assert_eq!(window.find("groups-create").disabled(), Some(true));
        assert_eq!(window.find("groups-create").label(), Some("Starting…"));
    })
    .expect("window open");
    let created = drain(&commands)
        .iter()
        .filter(|command| matches!(command, Command::Group(GroupCommand::Create { .. })))
        .count();
    assert_eq!(created, 1, "a second press must not start a second group");
    // A refusal lets the person try again.
    group_event(
        &events,
        GroupEvent::Problem(GroupProblem::Other("Give the group a name.".into())),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find("groups-create").disabled(), Some(true));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn a_leave_question_does_not_follow_you_into_another_group(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Memberships(vec![
            membership("Family", 0, 2, true),
            membership("Work", 7, 12, false),
        ]),
    );
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "people");
        press(window, cx, "groups-leave-ask");
        assert!(window.find("groups-leave-confirm").visible());
    })
    .expect("window open");
    // The other group comes on screen with the question still unanswered.
    group_event(
        &events,
        GroupEvent::Memberships(vec![
            membership("Family", 0, 2, false),
            membership("Work", 7, 12, true),
        ]),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        page(window, cx, "people");
        assert!(
            window.try_find("groups-leave-confirm").is_none(),
            "the question was asked about the other group"
        );
        assert!(window.try_find("groups-leave").is_none());
    })
    .expect("window open");
    assert!(!drain(&commands).contains(&Command::Group(GroupCommand::Leave)));
}

#[gpui_kit::test]
fn a_note_saved_after_an_unrelated_problem_is_still_shown_as_shared(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        window.click("groups-share-input", cx);
        window.input("Bins go out on Thursday", cx);
        window.render_frame(cx);
        window.click("groups-share", cx);
    })
    .expect("window open");
    settle(cx);
    drain(&commands);
    // Something else went wrong meanwhile; the note itself is then saved.
    group_event(
        &events,
        GroupEvent::Problem(GroupProblem::Other("That invite ran out.".into())),
    );
    let mut saved = dads_detail();
    saved.author = MUM;
    saved.id = OpHash([8; 32]);
    saved.text = "Bins go out on Thursday".into();
    group_event(&events, GroupEvent::Knowledge(vec![saved]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("groups-share-status")
                .label()
                .is_some_and(|label| label.starts_with("Shared.")),
            "the note is in the list, so it is not offered for sharing again"
        );
        assert_eq!(window.find("groups-share").disabled(), Some(true));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn a_circle_keeps_its_name_and_people_until_it_is_saved(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 3200.);
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "departments");
        // A name with no letter or number says so instead of doing nothing.
        window.click("groups-department-name", cx);
        window.input("!!!", cx);
        window.click("groups-department-save", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-department-problem").label(),
            Some("A circle's name needs at least one letter or number.")
        );
    })
    .expect("window open");
    assert!(
        !drain(&commands)
            .iter()
            .any(|command| matches!(command, Command::Group(GroupCommand::SetDepartment { .. })))
    );
}

#[gpui_kit::test]
fn an_existing_circle_is_found_by_its_name_and_the_form_waits_for_the_save(
    cx: &mut TestAppContext,
) {
    let (window, shell, commands, events) = open(cx, 1280., 3200.);
    // A circle whose saved id is not what its name would make today.
    let mut roster = family();
    let slug = sovra_core::swarm::department::DepartmentId::new("old-legal-id").expect("valid");
    let id = sovra_core::group::department_ref(&roster.group, &slug);
    let me = roster.owner_of(&MUM).expect("Mum").person;
    roster.departments.insert(
        id,
        sovra_core::group::GroupDepartment {
            slug,
            name: "Legal".into(),
            members: BTreeSet::new(),
            ever: BTreeSet::new(),
        },
    );
    group_event(
        &events,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(roster.clone()),
        },
    );
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        page(window, cx, "departments");
        window.click(("groups-department-person", 0usize), cx);
        window.click("groups-department-name", cx);
        window.input("  legal ", cx);
        window.click("groups-department-save", cx);
        window.render_frame(cx);
    })
    .expect("window open");
    settle(cx);
    let sent = drain(&commands);
    let saved = sent.iter().find_map(|command| match command {
        Command::Group(GroupCommand::SetDepartment { slug, members, .. }) => {
            Some((slug.as_str().to_owned(), members.clone()))
        }
        _ => None,
    });
    let (saved_slug, members) = saved.expect("the circle is sent");
    assert_eq!(
        saved_slug, "old-legal-id",
        "the circle shown as Legal is changed, not a new one made"
    );
    assert_eq!(members.len(), 1);
    // A refusal keeps everything in place.
    group_event(
        &events,
        GroupEvent::Problem(GroupProblem::Other("Only an admin can do that.".into())),
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("groups-department-save", cx);
    })
    .expect("window open");
    settle(cx);
    assert!(
        drain(&commands).iter().any(|command| matches!(
            command,
            Command::Group(GroupCommand::SetDepartment { slug, members, .. })
                if slug.as_str() == "old-legal-id" && members.len() == 1
        )),
        "the name and the ticked people are still there to send again"
    );
    // Saved: the form is emptied for the next circle.
    if let Some(circle) = roster.departments.get_mut(&id) {
        circle.members = members;
    }
    let _ = me;
    group_event(&events, GroupEvent::Changed(roster));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("groups-department-save", cx);
    })
    .expect("window open");
    settle(cx);
    assert!(
        !drain(&commands)
            .iter()
            .any(|command| matches!(command, Command::Group(GroupCommand::SetDepartment { .. }))),
        "a saved circle empties the form"
    );
}

#[gpui_kit::test]
fn group_starters_make_editable_drafts_without_sending(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (window, shell, commands, events) = open(cx, width, height);
        in_group_as(&events, MUM, family());
        settle(cx);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
            window.render_frame(cx);
            drain(&commands);
            assert_eq!(window.find("groups-header").label(), Some("Family"));
            let column = window.find("groups-column").bounds();
            for id in [
                "groups-note-meeting",
                "groups-note-list",
                "groups-how-toggle",
                "groups-network-details",
            ] {
                let bounds = window.find(id).bounds();
                assert!(bounds.left() >= column.left() - px(1.));
                assert!(bounds.right() <= column.right() + px(1.));
            }
            press(window, cx, ("groups-share-just", 0usize));
            press(window, cx, "groups-note-list");
            assert!(window.try_find("groups-note-meeting").is_none());
            window.input("milk", cx);
            window.render_frame(cx);
            page(window, cx, "ask");
            assert_eq!(window.find("groups-ask").disabled(), Some(true));
            assert!(window.find("groups-ask-contact").bounds().right() <= column.right() + px(1.));
            press(window, cx, "groups-ask-date");
            assert!(window.try_find("groups-ask-contact").is_none());
            assert!(!drain(&commands).iter().any(|command| matches!(
                command,
                Command::Group(GroupCommand::Share { .. } | GroupCommand::AskGroup { .. })
            )));
            press(window, cx, "groups-ask");
            assert_eq!(window.find("groups-ask").disabled(), Some(true));
            page(window, cx, "notes");
            press(window, cx, "groups-share");
        })
        .expect("window open");
        let sent = drain(&commands);
        assert!(sent.contains(&Command::Group(GroupCommand::AskGroup {
            question: "When is our next meeting?".into(),
        })));
        assert!(sent.contains(&Command::Group(GroupCommand::Share {
            text: "Please pick up milk".into(),
            about: Vec::new(),
            with: Some(PersonId([20; 32])),
        })));
    }
}

#[gpui_kit::test]
fn switching_groups_keeps_private_drafts_and_their_recipient_together(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1280., 2400.);
    let show = |family_shown| {
        group_event(
            &events,
            GroupEvent::Memberships(vec![
                membership("Family", 0, 2, family_shown),
                membership("Work", 7, 2, !family_shown),
            ]),
        );
        let mut group = family();
        if !family_shown {
            group.group = GroupId([7; 32]);
            group.name = "Work".into();
        }
        in_group_as(&events, MUM, group);
    };
    show(true);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
        press(window, cx, ("groups-share-just", 0usize));
        press(window, cx, "groups-share-input");
        window.input("Surprise party", cx);
        page(window, cx, "ask");
        press(window, cx, "groups-ask-contact");
        press(window, cx, "groups-switch-toggle");
        press(window, cx, ("groups-switch", 1usize));
    })
    .expect("window open");
    show(false);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("groups-header").label(), Some("Work"));
        assert_eq!(window.find("groups-share").disabled(), Some(true));
        page(window, cx, "ask");
        assert_eq!(window.find("groups-ask").disabled(), Some(true));
        press(window, cx, "groups-switch-toggle");
        press(window, cx, ("groups-switch", 0usize));
    })
    .expect("window open");
    show(true);
    settle(cx);
    drain(&commands);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        press(window, cx, "groups-share");
        page(window, cx, "ask");
        press(window, cx, "groups-ask");
    })
    .expect("window open");
    let sent = drain(&commands);
    assert!(sent.contains(&Command::Group(GroupCommand::Share {
        text: "Surprise party".into(),
        about: Vec::new(),
        with: Some(PersonId([20; 32])),
    })));
    assert!(sent.contains(&Command::Group(GroupCommand::AskGroup {
        question: "Who is our plumber?".into(),
    })));
}
