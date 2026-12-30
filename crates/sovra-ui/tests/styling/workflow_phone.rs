//! A paired phone beside a window with a workflow: what it sees, and what the window sends
//! when it presses something.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use serde_json::Value as Json;
use sovra_core::development::UiRequest;
use sovra_core::group::DeviceId;
use sovra_core::remote_control::{PairedPhone, RemoteCommand, RemoteEvent, RemoteState};
use sovra_core::{Command, Event};

use super::workflow_building::{Desk, settle};

const PHONE: DeviceId = DeviceId([9; 32]);

/// One request from a paired phone, answered the way the phone receives it,
/// and what the window sent before it answered.
pub(super) fn phone(
    desk: &Desk,
    cx: &mut TestAppContext,
    revision: Option<&str>,
    request: UiRequest,
) -> (Json, Vec<Command>) {
    desk.events
        .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
            generation: PHONE,
            phone: PHONE,
            session: PHONE,
            request_id: 1,
            revision: revision.map(str::to_owned),
            request,
            deadline: Instant::now() + Duration::from_secs(3),
        })))
        .unwrap();
    settle(cx);
    let mut sent = Vec::new();
    loop {
        match desk.commands.try_recv().expect("a reply to the phone") {
            Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => {
                let reply =
                    result.unwrap_or_else(|failure| panic!("the phone was refused: {failure:?}"));
                return (reply, sent);
            }
            command => sent.push(command),
        }
    }
}

/// The phone presses the control with this name, against a fresh look. Returns what the
/// window sent for it.
pub(super) fn phone_sends(desk: &Desk, cx: &mut TestAppContext, name: &str) -> Vec<Command> {
    let (look, _) = phone(desk, cx, None, UiRequest::Inspect {});
    let target = look["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| element["visible"] == true && element["label"] == name)
        .unwrap_or_else(|| panic!("a phone sees no {name:?}"))["target"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, mut sent) = phone(
        desk,
        cx,
        look["revision"].as_str(),
        UiRequest::Click { target },
    );
    sent.extend(std::iter::from_fn(|| desk.commands.try_recv().ok()));
    sent
}

/// The phone called "Test phone" connects.
pub(super) fn connect_phone(desk: &Desk, cx: &mut TestAppContext) {
    desk.events
        .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::State(
            RemoteState {
                generation: Some(PHONE),
                connected_phone: Some(PHONE),
                session: Some(PHONE),
                phones: vec![PairedPhone {
                    device: PHONE,
                    name: "Test phone".into(),
                }],
                ..RemoteState::default()
            },
        ))))
        .unwrap();
    settle(cx);
}
