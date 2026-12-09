//! macOS authorization runs before `CoreAudio` can deliver zero-filled buffers.

use macos_privacy::{AuthorizationStatus, Permission, Requestable};
use sovra_core::voice::{AudioControl, AudioError, AudioInputStatus, MicrophoneIssue};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

pub(super) fn authorize(
    controls: &Receiver<AudioControl>,
    status: &dyn Fn(AudioInputStatus),
) -> Result<bool, AudioError> {
    let initial = macos_privacy::status(Permission::Microphone)
        .known()
        .ok_or_else(|| {
            AudioError::Device(
                "Couldn't check microphone permission. Restart Sovra and try again.".into(),
            )
        })?;
    tracing::debug!(?initial, "microphone authorization");
    authorize_with(initial, controls, status, |reply| {
        macos_privacy::request_with_callback(Requestable::Microphone, move |answer| {
            tracing::debug!(?answer, "microphone authorization response");
            let _ = reply.send(answer);
        })
        .map_err(|error| AudioError::Device(format!("Couldn't request microphone access: {error}")))
    })
}

fn authorize_with(
    initial: AuthorizationStatus,
    controls: &Receiver<AudioControl>,
    status: &dyn Fn(AudioInputStatus),
    request: impl FnOnce(mpsc::Sender<AuthorizationStatus>) -> Result<(), AudioError>,
) -> Result<bool, AudioError> {
    let answer = if initial == AuthorizationStatus::NotDetermined {
        status(AudioInputStatus::PermissionRequested);
        let (reply, response) = mpsc::channel();
        request(reply)?;
        let started = Instant::now();
        loop {
            // Cancellation wins even when a permission answer arrives at the same time.
            if cancelled(controls) {
                return Ok(false);
            }
            match response.recv_timeout(Duration::from_millis(50)) {
                Ok(answer) => break answer,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(AudioError::Device(
                        "The microphone permission request closed. Try again.".into(),
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if started.elapsed() >= Duration::from_secs(120) {
                return Err(AudioError::Device("Microphone access is still waiting for your answer. Respond to the system prompt, then try again.".into()));
            }
        }
    } else {
        initial
    };
    if cancelled(controls) {
        return Ok(false);
    }
    match answer {
        AuthorizationStatus::Authorized => Ok(true),
        AuthorizationStatus::Denied => Err(AudioError::Permission(MicrophoneIssue::Denied)),
        AuthorizationStatus::Restricted => Err(AudioError::Permission(MicrophoneIssue::Restricted)),
        AuthorizationStatus::NotDetermined => Err(AudioError::Device(
            "Microphone permission wasn't granted. Try again and respond to the system prompt."
                .into(),
        )),
    }
}

fn cancelled(controls: &Receiver<AudioControl>) -> bool {
    loop {
        match controls.try_recv() {
            Ok(AudioControl::Cancel | AudioControl::Finish) | Err(TryRecvError::Disconnected) => {
                return true;
            }
            Ok(AudioControl::Pause | AudioControl::Resume) => {}
            Err(TryRecvError::Empty) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_denials_never_prompt_or_allow_capture() {
        let (_control, controls) = mpsc::channel();
        for initial in [AuthorizationStatus::Denied, AuthorizationStatus::Restricted] {
            let result = authorize_with(initial, &controls, &|_| {}, |_| {
                panic!("macOS cannot prompt again after a denial")
            });
            assert!(matches!(result, Err(AudioError::Permission(_))));
        }
        assert!(
            authorize_with(AuthorizationStatus::Authorized, &controls, &|_| {}, |_| {
                panic!("already authorized")
            })
            .unwrap()
        );
    }

    #[test]
    fn first_use_waits_for_the_system_answer_and_preserves_denial() {
        let (_control, controls) = mpsc::channel();
        let result = authorize_with(
            AuthorizationStatus::NotDetermined,
            &controls,
            &|status| {
                assert_eq!(status, AudioInputStatus::PermissionRequested);
            },
            |reply| {
                reply.send(AuthorizationStatus::Denied).unwrap();
                Ok(())
            },
        );
        assert!(matches!(
            result,
            Err(AudioError::Permission(MicrophoneIssue::Denied))
        ));
    }

    #[test]
    fn cancelling_a_pending_prompt_never_starts_recording_after_a_late_grant() {
        let (control, controls) = mpsc::channel();
        let mut late_reply = None;
        let allowed = authorize_with(
            AuthorizationStatus::NotDetermined,
            &controls,
            &|_| {},
            |reply| {
                late_reply = Some(reply);
                control.send(AudioControl::Cancel).unwrap();
                Ok(())
            },
        )
        .unwrap();
        assert!(!allowed);
        assert!(
            late_reply
                .unwrap()
                .send(AuthorizationStatus::Authorized)
                .is_err()
        );
    }
}
