//! Public Windows consent checks for the shipped unpackaged desktop executable.
use sovra_core::voice::MicrophoneIssue;
use windows::Security::Authorization::AppCapabilityAccess::{
    AppCapability, AppCapabilityAccessStatus,
};

pub(super) fn denial() -> Option<MicrophoneIssue> {
    let access = AppCapability::Create(&windows::core::HSTRING::from("microphone"))
        .and_then(|capability| capability.CheckAccess());
    match access {
        Ok(status) => classify(status),
        Err(error) => {
            // Older Windows and unpackaged apps may not support this query.
            // The device open remains authoritative; an unknown result is not a grant.
            tracing::debug!(%error, "microphone consent query unavailable");
            None
        }
    }
}

fn classify(status: AppCapabilityAccessStatus) -> Option<MicrophoneIssue> {
    match status {
        // A system denial can be the global desktop-app toggle, not just MDM.
        AppCapabilityAccessStatus::DeniedByUser | AppCapabilityAccessStatus::DeniedBySystem => {
            Some(MicrophoneIssue::Denied)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_consent_denials_are_recoverable_and_unknown_is_not_fabricated() {
        assert_eq!(
            classify(AppCapabilityAccessStatus::DeniedByUser),
            Some(MicrophoneIssue::Denied)
        );
        assert_eq!(
            classify(AppCapabilityAccessStatus::DeniedBySystem),
            Some(MicrophoneIssue::Denied)
        );
        for status in [
            AppCapabilityAccessStatus::Allowed,
            AppCapabilityAccessStatus::NotDeclaredByApp,
            AppCapabilityAccessStatus::UserPromptRequired,
            AppCapabilityAccessStatus(-1),
        ] {
            assert_eq!(classify(status), None);
        }
    }
}
