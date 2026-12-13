//! Whether a web request should drive the visible Chrome window, which browser
//! that is, and the one setup step still missing.
//!
//! No IO. The runtime looks at this computer and then calls these functions.

use std::future::Future;

/// Tool name the router uses when a request needs the visible Chrome window.
pub const CHROME_HELPER_ID: &str = "ChromeHelper";

/// Page Sovra opens when Google Chrome is not installed.
pub const CHROME_INSTALL_URL: &str = "https://www.google.com/chrome/";

/// Page Sovra opens when Chrome still has to confirm the helper.
pub const CHROME_EXTENSIONS_URL: &str = "chrome://extensions";

/// In-app step. Sovra writes the connection itself.
pub const CHROME_HOST_SCREEN: &str = "sovra://chrome-host";

const CHROME_MISSING_GUIDE: &str = "Google Chrome is not on this computer. Sovra will open the Chrome download page. Install Chrome, then press Set up Chrome again.";

const EXTENSION_MISSING_GUIDE: &str = "Sovra has prepared the helper. Chrome will open its extensions page, and the helper folder will open beside it. Turn on the switch at the top right, press Load unpacked, and choose that folder. Then press Set up Chrome again.";

const HOST_MISSING_GUIDE: &str = "Sovra will connect the helper on this computer. Press Set up Chrome. This step stays on this computer.";

const READY_GUIDE: &str = "Chrome is ready. Ask Sovra to open a site, and watch the window. Press Stop in Chrome when you want it to end. Sovra will not type a password or a card number.";

/// What kind of web request this is, when it is a web request at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebRoute {
    /// A short lookup. The built-in keyless search can answer it.
    KeylessSearch,
    /// Open a site, follow links, type, or read across pages in Chrome.
    ChromeHelper,
}

/// Which browser a visible session may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserChoice {
    /// The person's installed Google Chrome. The window is visible.
    GoogleChrome,
    /// Chrome is missing. Open the download page and show the guide.
    InstallGoogleChrome {
        url: &'static str,
        guide: &'static str,
    },
}

/// The one gap still in the way, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupGap {
    Ready,
    Chrome,
    Extension,
    Host,
}

/// The single next screen and the short note that goes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetupStep {
    pub gap: SetupGap,
    pub screen: &'static str,
    pub guide: &'static str,
}

/// How Sovra launches the browser the person watches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleLaunch {
    pub browser: &'static str,
    pub visible: bool,
    pub headless: bool,
}

/// Complex browsing uses Chrome. A short lookup stays on the keyless search.
/// Anything that is not a web request returns `None`.
pub fn route_web_request(prompt: &str) -> Option<WebRoute> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() || crate::web_search::refuses_web_search(trimmed) {
        return None;
    }
    if is_complex_web_task(trimmed) {
        return Some(WebRoute::ChromeHelper);
    }
    if crate::web_search::is_explicit_web_search(trimmed)
        || crate::routing::needs_current_facts(trimmed)
    {
        return Some(WebRoute::KeylessSearch);
    }
    None
}

/// Installed Google Chrome, or the download page. Never another browser.
pub fn choose_browser(google_chrome_installed: bool) -> BrowserChoice {
    if google_chrome_installed {
        BrowserChoice::GoogleChrome
    } else {
        BrowserChoice::InstallGoogleChrome {
            url: CHROME_INSTALL_URL,
            guide: CHROME_MISSING_GUIDE,
        }
    }
}

/// The launch for an installed Chrome. Missing Chrome has no hidden fallback.
pub fn user_launch(choice: BrowserChoice) -> Option<VisibleLaunch> {
    match choice {
        BrowserChoice::GoogleChrome => Some(VisibleLaunch {
            browser: "Google Chrome",
            visible: true,
            headless: false,
        }),
        BrowserChoice::InstallGoogleChrome { .. } => None,
    }
}

/// Chrome first, then the helper in Chrome, then the connection Sovra can write.
pub fn next_setup_step(
    google_chrome_installed: bool,
    extension_loaded: bool,
    host_registered: bool,
) -> SetupStep {
    if !google_chrome_installed {
        return SetupStep {
            gap: SetupGap::Chrome,
            screen: CHROME_INSTALL_URL,
            guide: CHROME_MISSING_GUIDE,
        };
    }
    if !extension_loaded {
        return SetupStep {
            gap: SetupGap::Extension,
            screen: CHROME_EXTENSIONS_URL,
            guide: EXTENSION_MISSING_GUIDE,
        };
    }
    if !host_registered {
        return SetupStep {
            gap: SetupGap::Host,
            screen: CHROME_HOST_SCREEN,
            guide: HOST_MISSING_GUIDE,
        };
    }
    SetupStep {
        gap: SetupGap::Ready,
        screen: "",
        guide: READY_GUIDE,
    }
}

/// Screens the one setup action opens. The host step is written by Sovra, so it
/// opens nothing. The extension step also opens the helper folder.
pub fn setup_screens(step: SetupStep, helper_folder: &str) -> Vec<String> {
    screens_for(step.gap, step.screen, helper_folder)
}

/// Same decision as [`setup_screens`] for a step whose screen is an owned string.
pub fn screens_for(gap: SetupGap, screen: &str, helper_folder: &str) -> Vec<String> {
    match gap {
        SetupGap::Chrome => vec![screen.to_owned()],
        SetupGap::Extension => vec![screen.to_owned(), helper_folder.to_owned()],
        SetupGap::Host | SetupGap::Ready => Vec::new(),
    }
}

/// One request from the window: install what this computer allows, then show the
/// single screen that is still needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChromeCommand {
    Prepare,
}

/// What the window shows after that request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeStatus {
    pub gap: SetupGap,
    pub screen: String,
    pub guide: String,
}

impl ChromeStatus {
    pub fn from_step(step: SetupStep) -> Self {
        Self {
            gap: step.gap,
            screen: step.screen.to_owned(),
            guide: step.guide.to_owned(),
        }
    }
}

/// One thing the helper may do in the visible window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChromeAction {
    Open(String),
    Snapshot,
    Click(String),
    Fill { field: String, text: String },
    Scroll(String),
    Stop,
}

pub type ChromeFuture = std::pin::Pin<Box<dyn Future<Output = Result<String, String>> + Send>>;

/// The runtime's bridge to the visible Chrome window.
pub trait ChromeControl: Send + Sync + std::fmt::Debug {
    fn perform(&self, action: ChromeAction) -> ChromeFuture;
}

/// Every sentence a person can see on the setup path.
pub fn setup_guides() -> [&'static str; 4] {
    [
        CHROME_MISSING_GUIDE,
        EXTENSION_MISSING_GUIDE,
        HOST_MISSING_GUIDE,
        READY_GUIDE,
    ]
}

fn is_complex_web_task(prompt: &str) -> bool {
    let lower = prompt.to_lowercase().replace('’', "'");
    const BROWSE: &[&str] = &[
        "open the",
        "open a ",
        "go to the",
        "go to their",
        "visit the",
        "visit their",
        "follow the link",
        "follow links",
        "click the",
        "click through",
        "search box",
        "type into",
        "across sites",
        "across the sites",
        "several pages",
        "each page",
        "each result",
        "first result",
        "then open",
        "look through",
        "browse the",
        "browse their",
        "read the page",
        "read the pages",
        "in chrome",
        "in the browser",
    ];
    const WEB: &[&str] = &[
        "website",
        "web site",
        "their site",
        "the site",
        "chrome",
        "browser",
        "http://",
        "https://",
        "www.",
        " page",
        " link",
        " online",
    ];
    let browsing = BROWSE.iter().any(|phrase| lower.contains(phrase));
    let web = WEB.iter().any(|cue| lower.contains(cue))
        || crate::web_search::is_explicit_web_search(&lower);
    browsing && web
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complex_request_selects_chrome_and_a_lookup_stays_keyless() {
        assert_eq!(
            route_web_request(
                "Open the library website, search for botany, and tell me what the first result says."
            ),
            Some(WebRoute::ChromeHelper)
        );
        assert_eq!(
            route_web_request("Go to their website and follow the link to opening hours."),
            Some(WebRoute::ChromeHelper)
        );
        assert_eq!(
            route_web_request("Compare the prices across the sites and read each page."),
            Some(WebRoute::ChromeHelper)
        );
        assert_eq!(
            route_web_request("What's the weather in Paris today?"),
            Some(WebRoute::KeylessSearch)
        );
        assert_eq!(
            route_web_request("search the web for rust release notes"),
            Some(WebRoute::KeylessSearch)
        );
        assert_eq!(route_web_request("debug this rust code"), None);
        assert_eq!(route_web_request("Open the folder on my computer"), None);
        assert_eq!(
            route_web_request("Do not search the web. Open the museum website and read the page."),
            None
        );
    }

    #[test]
    fn browser_choice_is_google_chrome_or_its_download_page() {
        assert_eq!(choose_browser(true), BrowserChoice::GoogleChrome);
        assert_eq!(
            user_launch(BrowserChoice::GoogleChrome),
            Some(VisibleLaunch {
                browser: "Google Chrome",
                visible: true,
                headless: false,
            })
        );
        match choose_browser(false) {
            BrowserChoice::InstallGoogleChrome { url, guide } => {
                assert_eq!(url, CHROME_INSTALL_URL);
                assert!(guide.contains("Chrome download"));
                assert!(user_launch(BrowserChoice::InstallGoogleChrome { url, guide }).is_none());
            }
            BrowserChoice::GoogleChrome => {
                panic!("missing Chrome must not pretend it is installed")
            }
        }
    }

    #[test]
    fn each_missing_part_names_one_screen_and_a_plain_guide() {
        let chrome = next_setup_step(false, false, false);
        assert_eq!(chrome.gap, SetupGap::Chrome);
        assert_eq!(chrome.screen, CHROME_INSTALL_URL);

        let extension = next_setup_step(true, false, false);
        assert_eq!(extension.gap, SetupGap::Extension);
        assert_eq!(extension.screen, CHROME_EXTENSIONS_URL);

        let host = next_setup_step(true, true, false);
        assert_eq!(host.gap, SetupGap::Host);
        assert_eq!(host.screen, CHROME_HOST_SCREEN);

        let ready = next_setup_step(true, true, true);
        assert_eq!(ready.gap, SetupGap::Ready);
        assert!(ready.screen.is_empty());

        for guide in setup_guides() {
            let lower = guide.to_lowercase();
            assert!(!lower.contains("git clone"), "{guide}");
            assert!(!lower.contains("uv"), "{guide}");
            assert!(!lower.contains("mcpservers"), "{guide}");
            assert!(!lower.contains("developer mode"), "{guide}");
            assert!(!lower.contains("paste"), "{guide}");
            assert!(!guide.is_empty());
        }
    }
}
