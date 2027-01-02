//! **What may Family ask about?**: the row that leads there, the list, its count and
//! empty states, the one-time note, and doing it all with the keyboard.

use sovra_core::FactId;
use sovra_core::development::UiRequest;
use sovra_core::group::{AnswerChoice, AnswerChoices, AnswerReady, HeldBack};
use sovra_core::remote_control::{PairedPhone, RemoteCommand, RemoteEvent, RemoteState};

use super::*;

fn group() -> GroupId {
    family().group
}

fn choice(n: usize, said: &str) -> AnswerChoice {
    AnswerChoice {
        id: FactId(format!("fact:{n}")),
        said: said.into(),
        held_back: None,
        reworded: false,
    }
}

fn list(search: &str, choices: Vec<AnswerChoice>) -> AnswerChoices {
    AnswerChoices {
        group: group(),
        search: search.into(),
        choices,
        next: None,
        further: false,
        failed: false,
    }
}

fn shown(events: &async_channel::Sender<Event>, found: AnswerChoices) {
    group_event(events, GroupEvent::AnswerChoices(Box::new(found)));
}

fn ready(events: &async_channel::Sender<Event>, details: usize) {
    group_event(
        events,
        GroupEvent::AnswerReady {
            group: group(),
            ready: AnswerReady {
                details,
                paused: false,
            },
        },
    );
}

fn settings(events: &async_channel::Sender<Event>, answer: bool, ticked: &[usize]) {
    group_event(
        events,
        GroupEvent::Federated {
            settings: FederatedSettings {
                answer,
                details: ticked.iter().map(|n| FactId(format!("fact:{n}"))).collect(),
                details_explained: true,
                ..FederatedSettings::default()
            },
            recent: Vec::new(),
        },
    );
}

/// What the page asked of this computer, for the group on screen only.
fn asked(commands: &async_channel::Receiver<Command>) -> Vec<GroupCommand> {
    drain(commands)
        .into_iter()
        .filter_map(|command| match command {
            Command::Group(GroupCommand::In { group: to, command }) => {
                assert_eq!(to, group(), "every choice names its group");
                Some(*command)
            }
            _ => None,
        })
        .collect()
}

fn in_family(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (
    WindowHandle<Root>,
    Entity<Shell>,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
) {
    let (window, shell, commands, events) = open(cx, width, height);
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
    })
    .expect("window open");
    (window, shell, commands, events)
}

#[gpui_kit::test]
fn turning_answering_on_with_nothing_ticked_says_so_and_leads_to_the_list(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = in_family(cx, 1280., 1600.);
    settings(&events, true, &[]);
    ready(&events, 0);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        page(window, cx, "ask");
        assert!(window.find("groups-answer-choose").visible());
        press(window, cx, "groups-answer-choose");
        assert!(window.find("groups-answer-details").visible());
        assert!(
            window
                .find("groups-answer-count")
                .label()
                .is_some_and(|line| line
                    == "Sovra has nothing to answer with yet. Choose what Family may ask about."),
        );
        assert!(
            window.try_find("groups-answer-turn-on").is_none(),
            "answering is already on"
        );
    })
    .expect("window open");
    assert_eq!(
        asked(&commands),
        [GroupCommand::ListAnswerChoices {
            search: String::new(),
            after: None
        }]
    );

    // Nothing saved yet: it says what to do instead of showing an empty page.
    shown(&events, list("", Vec::new()));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("groups-answer-empty")
                .label()
                .is_some_and(|line| line.contains("Tell it something in a chat")),
        );
    })
    .expect("window open");

    // With remembering off nothing can be listed, which is not the same as nothing.
    group_event(
        &events,
        GroupEvent::AnswerReady {
            group: group(),
            ready: AnswerReady {
                details: 0,
                paused: true,
            },
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("groups-answer-empty")
                .label()
                .is_some_and(|line| line.contains("while remembering is off")),
        );
        assert_eq!(
            window.find("groups-answer-count").label(),
            Some("Nothing is answered while remembering is off.")
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn the_list_shows_the_words_the_group_reads_with_ticks_a_count_and_search(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = in_family(cx, 1280., 1800.);
    settings(&events, false, &[1]);
    ready(&events, 1);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        page(window, cx, "ask");
        press(window, cx, "groups-answer-choose");
    })
    .expect("window open");
    drain(&commands);
    let mut secret = choice(3, "Mum's api key is [REDACTED_SECRET]");
    secret.held_back = Some(HeldBack::Secret);
    let mut reworded = choice(4, "Mum's plumber is Ms Amber");
    reworded.reworded = true;
    shown(
        &events,
        AnswerChoices {
            next: Some(sovra_core::MemoryCursor {
                created_at: Timestamp(1),
                id: FactId("fact:2".into()),
            }),
            ..list(
                "",
                vec![
                    choice(1, "Mum's dentist is Dr Patel"),
                    choice(2, "Mum likes tea"),
                    secret,
                    reworded,
                ],
            )
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let tick = |n: usize| ("groups-answer-tick", n);
        assert_eq!(window.find(tick(0)).checked(), Some(true));
        assert_eq!(
            window.find(tick(0)).label(),
            Some("Mum's dentist is Dr Patel"),
            "the words the other person would read"
        );
        assert_eq!(window.find(tick(1)).checked(), Some(false));
        assert_eq!(
            window.find(tick(2)).disabled(),
            Some(true),
            "a password can't be ticked"
        );
        assert!(window.find(("groups-answer-note", 2usize)).visible());
        assert!(window.find(("groups-answer-note", 3usize)).visible());
        assert!(window.try_find(("groups-answer-note", 0usize)).is_none());
        assert_eq!(
            window.find("groups-answer-count").label(),
            Some("1 detail ticked for Family. Nothing is answered while this is off.")
        );
        press(window, cx, tick(1));
        press(window, cx, tick(0));
        press(window, cx, "groups-answer-turn-on");
        press(window, cx, "groups-answer-more");
    })
    .expect("window open");
    let sent = asked(&commands);
    assert!(sent.contains(&GroupCommand::SetAnswerDetail {
        id: FactId("fact:2".into()),
        on: true
    }));
    assert!(sent.contains(&GroupCommand::SetAnswerDetail {
        id: FactId("fact:1".into()),
        on: false
    }));
    assert!(sent.iter().any(|command| matches!(
        command,
        GroupCommand::SetFederated(settings) if settings.answer
    )));
    assert!(sent.iter().any(|command| matches!(
        command,
        GroupCommand::ListAnswerChoices { after: Some(_), .. }
    )));

    // The count follows what this computer says would really be used.
    settings(&events, true, &[1, 2, 4]);
    ready(&events, 4);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-answer-count").label(),
            Some("Family can ask about 4 details you ticked.")
        );
        window.click("groups-answer-search", cx);
        window.input("zebra", cx);
        window.render_frame(cx);
    })
    .expect("window open");
    assert!(asked(&commands).contains(&GroupCommand::ListAnswerChoices {
        search: "zebra".into(),
        after: None
    }));
    // A list for words that were typed before arrives late: it is not shown.
    shown(&events, list("zeb", vec![choice(9, "Late")]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("groups-answer-tick", 3usize)).visible());
    })
    .expect("window open");
    shown(&events, list("zebra", Vec::new()));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("groups-answer-empty").label(),
            Some("No saved detail has those words in it.")
        );
    })
    .expect("window open");
    shown(
        &events,
        AnswerChoices {
            failed: true,
            ..list("zebra", Vec::new())
        },
    );
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("groups-answer-failed").visible());
        press(window, cx, "groups-answer-retry");
    })
    .expect("window open");
    assert_eq!(asked(&commands).len(), 1);
}

#[gpui_kit::test]
fn someone_who_had_answering_on_is_told_once_wherever_they_are_in_groups(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = in_family(cx, 1280., 1600.);
    let waiting = || GroupEvent::Federated {
        settings: FederatedSettings {
            answer: true,
            ..FederatedSettings::default()
        },
        recent: Vec::new(),
    };
    group_event(&events, waiting());
    ready(&events, 0);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        page(window, cx, "notes");
        let notice = window.find("groups-answer-notice");
        assert!(notice.visible());
        assert!(
            notice
                .label()
                .is_some_and(|words| words.contains("stopped answering questions from Family"))
        );
        window.click("groups-answer-notice-later", cx);
    })
    .expect("window open");
    assert_eq!(asked(&commands), [GroupCommand::AnswerNoticeRead]);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("groups-answer-notice-choose", cx);
        window.render_frame(cx);
        assert!(window.find("groups-answer-details").visible());
        assert!(window.try_find("groups-answer-notice").is_none());
    })
    .expect("window open");
    assert_eq!(
        asked(&commands),
        [
            GroupCommand::AnswerNoticeRead,
            GroupCommand::ListAnswerChoices {
                search: String::new(),
                after: None
            }
        ]
    );
    settings(&events, true, &[]);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        press(window, cx, "groups-answer-back");
        assert!(window.try_find("groups-answer-details").is_none());
        assert!(window.try_find("groups-answer-notice").is_none());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn details_can_be_found_and_ticked_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = in_family(cx, 1280., 1600.);
    settings(&events, true, &[]);
    ready(&events, 0);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        // The skill leads to the same list as the button on the page.
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
        window.render_frame(cx);
        window.click("chat-composer-input", cx);
        window.input("/group-answers", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-open-action", cx);
        window.render_frame(cx);
        assert!(window.find("groups-answer-details").visible());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("groups-answer-details").is_none());

        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
        window.render_frame(cx);
        window.click("chat-composer-input", cx);
        window.input("/groups answers", cx);
        window.press("enter", cx);
    })
    .expect("window open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(window.find("groups-answer-details").visible());
        window.input("tea", cx);
        window.render_frame(cx);
    })
    .expect("window open");
    assert!(
        asked(&commands).contains(&GroupCommand::ListAnswerChoices {
            search: "tea".into(),
            after: None
        }),
        "the cursor starts in the search box"
    );
    shown(&events, list("tea", vec![choice(2, "Mum likes tea")]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("tab", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find(("groups-answer-tick", 0usize)).focused(),
            Some(true)
        );
        window.press("space", cx);
        window.render_frame(cx);
    })
    .expect("window open");
    assert_eq!(
        asked(&commands),
        [GroupCommand::SetAnswerDetail {
            id: FactId("fact:2".into()),
            on: true
        }]
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("groups-answer-details").is_none());
        assert!(window.find("groups-ai-settings").visible());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn the_list_fits_the_smallest_window_a_wide_one_and_double_text(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (window, _shell, _commands, events) = in_family(cx, width, height);
        settings(&events, true, &[1]);
        ready(&events, 1);
        settle(cx);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            page(window, cx, "ask");
            press(window, cx, "groups-answer-choose");
        })
        .expect("window open");
        shown(
            &events,
            list(
                "",
                vec![
                    choice(
                        1,
                        &"Mum's dentist is Dr Patel on the High Street. ".repeat(6),
                    ),
                    choice(2, "Mum likes tea"),
                ],
            ),
        );
        settle(cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let pane = window.find("groups-scroll").bounds();
            for n in [0usize, 1] {
                let row = window.find(("groups-answer-choice", n)).bounds();
                let tick = window.find(("groups-answer-tick", n)).bounds();
                assert!(
                    row.left() >= pane.left() - px(1.) && row.right() <= pane.right() + px(1.),
                    "{width}x{height}@{scale}: row {n} overflows"
                );
                assert!(
                    tick.bottom() <= row.bottom() + px(1.),
                    "{width}x{height}@{scale}: the words of {n} are cut off"
                );
            }
            // Every control can be scrolled to and used.
            press(window, cx, ("groups-answer-tick", 1usize));
            press(window, cx, "groups-answer-back");
            assert!(window.try_find("groups-answer-details").is_none());
        })
        .expect("window open");
    }
}

/// A phone that works this window does not say what a group may ask about: it is told
/// where to, and nothing is ticked. The person at the computer ticks as before.
#[gpui_kit::test]
fn a_phone_ticks_nothing_and_is_told_to_do_it_on_the_computer(cx: &mut TestAppContext) {
    const PHONE: DeviceId = DeviceId([9; 32]);
    let (window, _shell, commands, events) = in_family(cx, 1280., 1600.);
    let remote = |event: RemoteEvent, cx: &mut TestAppContext| {
        let event = Event::RemoteControl(Box::new(event));
        events.send_blocking(event).expect("the shell listens");
        settle(cx);
    };
    let paired = RemoteState {
        generation: Some(PHONE),
        connected_phone: Some(PHONE),
        session: Some(PHONE),
        phones: vec![PairedPhone {
            device: PHONE,
            name: "Test phone".into(),
        }],
        ..RemoteState::default()
    };
    remote(RemoteEvent::State(paired), cx);
    settings(&events, true, &[]);
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        page(window, cx, "ask");
        press(window, cx, "groups-answer-choose");
    })
    .expect("window open");
    shown(
        &events,
        list("", vec![choice(1, "The boiler is serviced in March")]),
    );
    settle(cx);
    drain(&commands);

    let phone = |revision: Option<String>, request: UiRequest, cx: &mut TestAppContext| {
        let asked = RemoteEvent::UiRequest {
            generation: PHONE,
            phone: PHONE,
            session: PHONE,
            request_id: 1,
            revision,
            request,
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        };
        remote(asked, cx);
        let (mut reply, mut sent) = (None, Vec::new());
        for command in drain(&commands) {
            match command {
                Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => {
                    reply = Some(result);
                }
                Command::Group(command) => sent.push(command),
                _ => {}
            }
        }
        (reply.expect("the phone is answered"), sent)
    };
    let seen = phone(None, UiRequest::Inspect {}, cx).0.expect("it looks");
    let tick = (seen["elements"].as_array().into_iter().flatten())
        .find(|element| {
            element["role"] == "CheckBox" && element["label"] == "The boiler is serviced in March"
        })
        .and_then(|element| element["target"].as_str())
        .unwrap_or_else(|| panic!("the tick is there: {}", seen["elements"]));
    let (reply, sent) = phone(
        seen["revision"].as_str().map(str::to_owned),
        UiRequest::Click {
            target: tick.to_owned(),
        },
        cx,
    );
    assert_eq!(
        reply.expect_err("it is not done").message,
        "Choose what this group may ask about on the computer."
    );
    assert_eq!(sent, [], "nothing is ticked");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        press(window, cx, ("groups-answer-tick", 0_usize));
    })
    .expect("window open");
    assert_eq!(
        asked(&commands),
        [GroupCommand::SetAnswerDetail {
            id: FactId("fact:1".into()),
            on: true
        }]
    );
}
