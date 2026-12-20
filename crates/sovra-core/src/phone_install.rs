//! Official phone release selection and state for the desktop handoff.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhonePlatform {
    Android,
    IPhone,
}

impl PhonePlatform {
    pub const fn repository(self) -> &'static str {
        match self {
            Self::Android => "Sovra-AI/SovraAndroid",
            Self::IPhone => "Sovra-AI/SovraiOS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallChannel {
    AndroidPackage,
    GooglePlay,
    AppStore,
    TestFlight,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneDownload {
    pub url: String,
    pub channel: InstallChannel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneLookupError {
    Unavailable,
    Busy,
    InvalidRelease,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneInstallCommand {
    Check {
        request: u64,
        platform: PhonePlatform,
    },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneInstallEvent {
    pub request: u64,
    pub result: PhoneInstallResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneInstallResult {
    Ready {
        download: PhoneDownload,
        qr: Vec<Vec<bool>>,
    },
    Unpublished,
    Failed(PhoneLookupError),
}

const PLAY_LINK: &str = "https://play.google.com/store/apps/details?id=ai.sovra.remote";

fn release_link<'a>(release: &'a Value, prefix: &str) -> Result<Option<&'a str>, PhoneLookupError> {
    let mut links = release["body"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.strip_prefix(prefix));
    let link = links.next();
    if links.next().is_some() {
        return Err(PhoneLookupError::InvalidRelease);
    }
    Ok(link)
}

/// GitHub's latest stable release is the publisher's install record. Fail closed
/// if a published installer entry is malformed; never select a different asset.
pub fn select_download(
    platform: PhonePlatform,
    release: &Value,
) -> Result<Option<PhoneDownload>, PhoneLookupError> {
    let invalid = PhoneLookupError::InvalidRelease;
    if release["draft"].as_bool() != Some(false) || release["prerelease"].as_bool() != Some(false) {
        return Err(invalid);
    }
    match platform {
        PhonePlatform::Android => {
            if let Some(url) = release_link(release, "Sovra Android install: ")? {
                return if url == PLAY_LINK {
                    Ok(Some(PhoneDownload {
                        url: url.into(),
                        channel: InstallChannel::GooglePlay,
                    }))
                } else {
                    Err(invalid)
                };
            }
            let assets = release["assets"].as_array().ok_or(invalid)?;
            let mut matches = assets
                .iter()
                .filter(|asset| asset["name"] == "sovra-android.apk");
            let Some(asset) = matches.next() else {
                return Ok(None);
            };
            let tag = release["tag_name"]
                .as_str()
                .filter(|tag| {
                    !tag.is_empty()
                        && tag.len() <= 64
                        && *tag != "."
                        && *tag != ".."
                        && tag
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                })
                .ok_or(invalid)?;
            let url = format!(
                "https://github.com/{}/releases/download/{tag}/sovra-android.apk",
                platform.repository()
            );
            if matches.next().is_some()
                || asset["state"] != "uploaded"
                || asset["size"].as_u64().is_none_or(|size| size == 0)
                || asset["browser_download_url"].as_str() != Some(url.as_str())
            {
                return Err(invalid);
            }
            Ok(Some(PhoneDownload {
                url,
                channel: InstallChannel::AndroidPackage,
            }))
        }
        PhonePlatform::IPhone => {
            let Some(url) = release_link(release, "Sovra iOS install: ")? else {
                return Ok(None);
            };
            let channel = if url
                .strip_prefix("https://apps.apple.com/app/id")
                .is_some_and(|id| {
                    !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit())
                }) {
                InstallChannel::AppStore
            } else if url
                .strip_prefix("https://testflight.apple.com/join/")
                .is_some_and(|code| {
                    code.len() == 8 && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
            {
                InstallChannel::TestFlight
            } else {
                return Err(invalid);
            };
            Ok(Some(PhoneDownload {
                url: url.into(),
                channel,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn android_uses_the_single_official_release_package() {
        let url =
            "https://github.com/Sovra-AI/SovraAndroid/releases/download/v1.2.3/sovra-android.apk";
        let mut release = json!({
            "draft": false, "prerelease": false, "tag_name": "v1.2.3",
            "assets": [{"name": "debug.apk", "browser_download_url": "https://other.example/debug.apk"}]
        });
        assert_eq!(select_download(PhonePlatform::Android, &release), Ok(None));
        release["assets"][0] = json!({
            "name": "sovra-android.apk", "state": "uploaded", "size": 100,
            "browser_download_url": url
        });
        assert_eq!(
            select_download(PhonePlatform::Android, &release),
            Ok(Some(PhoneDownload {
                url: url.into(),
                channel: InstallChannel::AndroidPackage
            }))
        );
        release["assets"][0]["browser_download_url"] = json!(format!("{url}?redirect=other"));
        assert_eq!(
            select_download(PhonePlatform::Android, &release),
            Err(PhoneLookupError::InvalidRelease)
        );
    }

    #[test]
    fn android_prefers_its_own_google_play_listing() {
        let mut release = json!({
            "draft": false, "prerelease": false,
            "body": "Sovra Android install: https://play.google.com/store/apps/details?id=ai.sovra.remote"
        });
        assert_eq!(
            select_download(PhonePlatform::Android, &release),
            Ok(Some(PhoneDownload {
                url: PLAY_LINK.into(),
                channel: InstallChannel::GooglePlay,
            }))
        );
        release["body"] = json!(format!("Sovra Android install: {PLAY_LINK}&id=other.app"));
        assert_eq!(
            select_download(PhonePlatform::Android, &release),
            Err(PhoneLookupError::InvalidRelease)
        );
    }

    #[test]
    fn iphone_requires_an_explicit_apple_distribution_link() {
        let mut release = json!({"draft": false, "prerelease": false, "body": "New fixes"});
        assert_eq!(select_download(PhonePlatform::IPhone, &release), Ok(None));
        for (url, channel) in [
            (
                "https://apps.apple.com/app/id123456789",
                InstallChannel::AppStore,
            ),
            (
                "https://testflight.apple.com/join/AbC1de23",
                InstallChannel::TestFlight,
            ),
        ] {
            release["body"] = json!(format!("Updates\nSovra iOS install: {url}"));
            assert_eq!(
                select_download(PhonePlatform::IPhone, &release),
                Ok(Some(PhoneDownload {
                    url: url.into(),
                    channel
                }))
            );
        }
        for url in [
            "https://apps.apple.com.evil.example/app/id123",
            "https://testflight.apple.com/join/AbC1de23?redirect=x",
            "https://github.com/Sovra-AI/SovraiOS/releases/download/v1/sovra.ipa",
        ] {
            release["body"] = json!(format!("Sovra iOS install: {url}"));
            assert_eq!(
                select_download(PhonePlatform::IPhone, &release),
                Err(PhoneLookupError::InvalidRelease)
            );
        }
        release["draft"] = json!(true);
        assert_eq!(
            select_download(PhonePlatform::IPhone, &release),
            Err(PhoneLookupError::InvalidRelease)
        );
    }
}
