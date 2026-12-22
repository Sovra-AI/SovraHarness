//! How long Sovra waits on a model service, and what the person is told when it
//! stops waiting.
//!
//! Two limits, because the model crates hide part of a reply. While a model streams
//! the arguments of a tool call (a whole file for `write_file`), the adapters hold
//! them until the call is complete, and `OpenRouter`'s keep-alive comments are
//! dropped before they become events. So "no event for a while" does not mean the
//! service went quiet; only the connection itself can tell. The transport's idle
//! limit counts every byte and ends a dead request; the event-level limit is a
//! backstop for a model that keeps writing one step for far too long.
//!
//! These limits are for the Code helper, which always streams. Chat and other
//! one-off calls keep the model crates' own 10-minute idle limit: a non-streaming
//! reply, or a reasoning model on a service that sends no keep-alives, can be
//! silent for minutes while it is still working.

use std::time::Duration;

use super::{ModelConnection, ProviderKind};

/// How long establishing a connection may take.
pub const CONNECT: Duration = Duration::from_secs(30);

/// How long a service on the internet may send nothing at all (not even a
/// keep-alive) before the request is given up.
pub const REMOTE_IDLE: Duration = Duration::from_mins(2);

/// The same for a model server on this computer: loading a large model before the
/// first byte can take minutes on an ordinary machine.
pub const LOCAL_IDLE: Duration = Duration::from_mins(10);

/// How long one step may go without finishing while the service keeps sending.
/// Longer than every idle limit, so a dead request is always ended by the idle
/// limit and told as the service's silence, never as a step that ran too long.
pub const STEP_BACKSTOP: Duration = Duration::from_mins(15);

/// Whether the connection's address is this computer (Ollama, LM Studio and the like).
pub fn is_this_computer(connection: &ModelConnection) -> bool {
    url::Url::parse(&connection.base_url).is_ok_and(|url| {
        url.host()
            .is_some_and(|host| crate::storage::host_is_this_computer(&host))
    })
}

/// The idle limit for requests to `connection`.
pub fn idle_for(connection: &ModelConnection) -> Duration {
    match connection.kind {
        ProviderKind::Ollama => LOCAL_IDLE,
        ProviderKind::OpenRouter | ProviderKind::OpenAiCompatible | ProviderKind::Anthropic => {
            if is_this_computer(connection) {
                LOCAL_IDLE
            } else {
                REMOTE_IDLE
            }
        }
    }
}

/// A duration in the words a person uses: whole minutes when it is whole minutes,
/// otherwise seconds (at least one).
pub fn spoken(duration: Duration) -> String {
    let secs = duration.as_secs();
    if secs >= 60 && secs.is_multiple_of(60) {
        match secs / 60 {
            1 => "1 minute".to_owned(),
            minutes => format!("{minutes} minutes"),
        }
    } else {
        match secs.max(1) {
            1 => "1 second".to_owned(),
            secs => format!("{secs} seconds"),
        }
    }
}

const ADVICE: &str =
    "Send the request again; if it keeps happening, pick another model under More.";

/// Shown when the service sent nothing for `idle`.
pub fn service_silent_message(idle: Duration) -> String {
    format!(
        "The AI service sent nothing for {}, so Sovra stopped waiting. {ADVICE}",
        spoken(idle)
    )
}

/// Shown when one step ran past the backstop while the service kept sending.
pub fn step_backstop_message(limit: Duration) -> String {
    format!(
        "The model has been writing for {} without finishing a step, so Sovra stopped waiting. {ADVICE}",
        spoken(limit)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(kind: ProviderKind, base_url: &str) -> ModelConnection {
        ModelConnection {
            base_url: base_url.to_owned(),
            ..ModelConnection::new("test", kind)
        }
    }

    #[test]
    fn services_on_this_computer_get_time_to_load_a_model() {
        for (kind, url) in [
            (ProviderKind::Ollama, "http://localhost:11434"),
            (ProviderKind::Ollama, "http://192.168.1.20:11434"),
            (ProviderKind::OpenAiCompatible, "http://127.0.0.1:1234/v1"),
            (ProviderKind::OpenAiCompatible, "http://[::1]:8080/v1"),
            (ProviderKind::Anthropic, "http://localhost:4000"),
        ] {
            assert_eq!(idle_for(&connection(kind, url)), LOCAL_IDLE, "{url}");
        }
    }

    #[test]
    fn services_on_the_internet_are_given_up_after_two_quiet_minutes() {
        for (kind, url) in [
            (ProviderKind::OpenRouter, "https://openrouter.ai/api/v1"),
            (ProviderKind::OpenAiCompatible, "https://api.example.com/v1"),
            (ProviderKind::Anthropic, "https://api.anthropic.com"),
            (ProviderKind::OpenAiCompatible, "not a url"),
        ] {
            assert_eq!(idle_for(&connection(kind, url)), REMOTE_IDLE, "{url}");
        }
    }

    #[test]
    fn the_step_backstop_outlasts_every_idle_limit() {
        for (kind, url) in [
            (ProviderKind::Ollama, "http://localhost:11434"),
            (ProviderKind::OpenRouter, "https://openrouter.ai/api/v1"),
            (ProviderKind::OpenAiCompatible, "http://127.0.0.1:1234/v1"),
            (ProviderKind::Anthropic, "https://api.anthropic.com"),
        ] {
            assert!(STEP_BACKSTOP > idle_for(&connection(kind, url)), "{url}");
        }
    }

    #[test]
    fn durations_read_as_people_say_them() {
        assert_eq!(spoken(Duration::from_secs(120)), "2 minutes");
        assert_eq!(spoken(Duration::from_secs(60)), "1 minute");
        assert_eq!(spoken(Duration::from_secs(90)), "90 seconds");
        assert_eq!(spoken(Duration::from_millis(300)), "1 second");
    }

    #[test]
    fn the_messages_say_what_happened_and_what_to_do() {
        assert_eq!(
            service_silent_message(REMOTE_IDLE),
            "The AI service sent nothing for 2 minutes, so Sovra stopped waiting. Send the request again; if it keeps happening, pick another model under More."
        );
        assert_eq!(
            step_backstop_message(STEP_BACKSTOP),
            "The model has been writing for 15 minutes without finishing a step, so Sovra stopped waiting. Send the request again; if it keeps happening, pick another model under More."
        );
    }
}
