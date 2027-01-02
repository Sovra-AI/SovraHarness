//! Whether a web request should drive the visible Chrome window, which browser
//! that is, and the one setup step still missing.
//!
//! No IO. The runtime looks at this computer and then calls these functions.

use std::future::Future;

use crate::web_search::refuses_web_search;

/// Tool name the router uses when a request needs the visible Chrome window.
pub const CHROME_HELPER_ID: &str = "ChromeHelper";

/// Names the Chrome gap. Sovra installs Chrome itself and does not open this page.
pub const CHROME_INSTALL_URL: &str = "https://www.google.com/chrome/";

/// Names the helper gap. Sovra loads the helper itself and does not open this page.
pub const CHROME_EXTENSIONS_URL: &str = "chrome://extensions";

/// Names the connection gap. Sovra writes the connection itself.
pub const CHROME_HOST_SCREEN: &str = "sovra://chrome-host";

const UNFINISHED_GUIDE: &str = "Sovra could not finish installing Chrome and its helper.";

const MISSING_GUIDE: &str = "Google Chrome is not on this computer, and Sovra could not add it. Install Google Chrome, then choose Install Chrome again.";

/// Another open Sovra holds the one connection Chrome offers.
pub const ELSEWHERE_GUIDE: &str =
    "Another open Sovra is already using Chrome. Close that one, then try again.";

const READY_GUIDE: &str = "Chrome is ready. Ask Sovra to open a site, and watch the window. To stop it, choose the Sovra button in Chrome's toolbar, then Stop. Sovra will not type a password or a card number.";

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
    /// Chrome is missing. Sovra installs it; the person has nothing to open.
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
    if trimmed.is_empty() || refuses_web_search(trimmed) {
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

/// The person goes on with the page Chrome already shows: "now click the first
/// book". `earlier` holds what they asked before, newest first.
///
/// Seen live: that request went to the web search, which made up an answer,
/// while the page that had it stood open.
pub fn continues_in_chrome<'a>(prompt: &str, earlier: impl IntoIterator<Item = &'a str>) -> bool {
    if !is_about_the_open_page(prompt) {
        return false;
    }
    for before in earlier {
        if route_web_request(before) == Some(WebRoute::ChromeHelper) {
            return true;
        }
        if !is_about_the_open_page(before) {
            return false;
        }
    }
    false
}

fn is_about_the_open_page(prompt: &str) -> bool {
    if refuses_web_search(prompt) || crate::web_search::is_explicit_web_search(prompt) {
        return false;
    }
    let lower = prompt.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let text = format!(" {} ", words.join(" "));
    words
        .iter()
        .any(|word| matches!(*word, "click" | "tap" | "scroll" | "press"))
        || [
            " the page ",
            " this page ",
            " that page ",
            " next page ",
            " previous page ",
            " the link ",
            " that link ",
            " the website ",
            " that website ",
            " the site ",
            " that site ",
            " the search box ",
            " go back ",
            " further down ",
        ]
        .iter()
        .any(|phrase| text.contains(phrase))
}

/// How many of the last messages a request for the browser covers. What the person asks
/// about the page names neither Chrome nor its address, and a helper may ask back.
const ASKED_LATELY: usize = 3;

/// Whether a reply may use the Chrome window. With web search on it always may. With it off
/// the window is no second way to search: it is only for what the person asked to open in
/// their own words, where they can watch it. Nobody watches a task that runs by itself.
///
/// `context` is `None` for a message that comes without its chat, so nobody is known to
/// have typed it.
pub fn may_use_chrome(
    web_search_on: bool,
    runs_by_itself: bool,
    context: Option<&crate::ConversationContext>,
) -> bool {
    web_search_on
        || !runs_by_itself && context.is_some_and(crate::ConversationContext::asked_for_chrome)
}

/// Whether the person asked for the browser themselves, and the message to answer still
/// goes with that. `said` holds the messages sent in this chat, newest first, each with
/// whether the person typed it.
pub fn asked_for_chrome<'a>(said: impl IntoIterator<Item = (&'a str, bool)>) -> bool {
    for (newer, (text, typed)) in said.into_iter().enumerate() {
        if typed && let Some(wanted) = asks_for_the_browser(text) {
            return wanted;
        }
        let searches =
            refuses_web_search(text) || route_web_request(text) == Some(WebRoute::KeylessSearch);
        if searches || newer + 1 >= ASKED_LATELY && !is_about_the_open_page(text) {
            return false;
        }
    }
    false
}

/// Which web pages a reply may have fetched by a service that is no search of Sovra's, such
/// as Google adding a page to a `NotebookLM` notebook. The address by itself can already carry
/// words out. It is the rule of [`may_use_chrome`], for one address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PagesToFetch {
    /// Web search is on.
    Any,
    /// It is off, and these are the messages the person typed lately: only a page whose
    /// address stands there.
    Typed(Vec<String>),
    /// It is off, and nobody is there: a task runs by itself.
    Nothing,
}

impl PagesToFetch {
    /// `context` is `None` for a message that comes without its chat, so nobody is known to
    /// have typed it.
    pub fn now(
        web_search_on: bool,
        runs_by_itself: bool,
        context: Option<&crate::ConversationContext>,
    ) -> Self {
        if web_search_on {
            Self::Any
        } else if runs_by_itself {
            Self::Nothing
        } else {
            let typed = context.map(crate::ConversationContext::typed_lately);
            Self::Typed(typed.unwrap_or_default().to_vec())
        }
    }

    /// Why `address` is not fetched, in words the helper can pass on.
    pub fn refusal(&self, address: &str) -> Option<&'static str> {
        match self {
            Self::Any => None,
            Self::Nothing => Some(TASK_FETCHES_NOTHING),
            Self::Typed(typed) => {
                let asked = (typed.iter().rev())
                    .find_map(|text| wants(text, |word| is_this_page(word, address)));
                (asked != Some(true)).then_some(ONLY_A_TYPED_ADDRESS)
            }
        }
    }
}

const TASK_FETCHES_NOTHING: &str = "Web search is off, so no web page or video was added. A task that runs by itself can add one only while Web search is on in Settings under Memory & tools.";
const ONLY_A_TYPED_ADDRESS: &str = "Web search is off, so no web page or video was added. While it is off, this works only with an address that the person typed in this chat. Ask them to type the whole address, or to turn on Web search in Settings under Memory & tools.";

/// Whether `word`, as a person wrote it, is `address` and nothing else. What the AI adds to
/// an address makes it another one.
fn is_this_page(word: &str, address: &str) -> bool {
    let (word, address) = (word.trim_start_matches(OPENING), same_for_all(address));
    let address = address.strip_suffix('/').unwrap_or(&address);
    web_address(word).is_some()
        && !address.is_empty()
        && (same_for_all(word).strip_prefix(address))
            .is_some_and(|rest| rest.chars().all(|c| c == '/' || CLOSING.contains(&c)))
}

/// An address without what makes no other page of it: `https://`, which people leave out, and
/// capitals in the name of the site.
fn same_for_all(address: &str) -> String {
    let address = address.trim();
    let rest = (["https://", "http://"].into_iter())
        .find_map(|start| {
            let (begins, rest) = address.split_at_checked(start.len())?;
            begins.eq_ignore_ascii_case(start).then_some(rest)
        })
        .unwrap_or(address);
    let site = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    format!("{}{}", rest[..site].to_lowercase(), &rest[site..])
}

/// `Some(true)` when the words name Chrome or the browser, or give an address to open.
/// `Some(false)` when they only say not to: "don't use Chrome".
fn asks_for_the_browser(text: &str) -> Option<bool> {
    let lower = text.to_lowercase();
    let opens = opens_an_address(&lower) || lower.split_whitespace().count() == 1;
    wants(&lower, |word| {
        word.split(|c: char| !c.is_alphanumeric())
            .any(|part| matches!(part, "chrome" | "browser"))
            || opens && web_address(word).is_some()
    })
}

/// `Some(true)` when one of the words is what `is_it` looks for, and `Some(false)` when the
/// person only says not to.
fn wants(text: &str, is_it: impl Fn(&str) -> bool) -> Option<bool> {
    let text = text.replace('’', "'");
    let (mut refused, mut answer) = (false, None);
    for word in text.split_inclusive(char::is_whitespace) {
        let bare = word.trim();
        if is_it(bare) {
            if !refused {
                return Some(true);
            }
            answer = Some(false);
        }
        let lower = bare.to_lowercase();
        refused |= (lower.split(|c: char| !(c.is_alphanumeric() || c == '\''))).any(|part| {
            matches!(
                part,
                "not" | "don't" | "dont" | "never" | "without" | "avoid" | "no"
            )
        });
        // "Not that one, open bbc.com": what is refused ends with its part of the sentence.
        if bare.ends_with(['.', ',', ';', ':', '!', '?']) || word.ends_with('\n') {
            refused = false;
        }
    }
    answer
}

/// What `/browse-the-web` sends. The shortcut asks for the browser, but the words after it
/// need not say so, and with web search off they are what allows it.
pub fn browse_request(request: &str, web_search_on: bool) -> String {
    if web_search_on || asks_for_the_browser(request) == Some(true) {
        request.to_owned()
    } else {
        format!("In Chrome: {request}")
    }
}

/// Installed Google Chrome, or the download page. Never another browser.
pub fn choose_browser(google_chrome_installed: bool) -> BrowserChoice {
    if google_chrome_installed {
        BrowserChoice::GoogleChrome
    } else {
        BrowserChoice::InstallGoogleChrome {
            url: CHROME_INSTALL_URL,
            guide: MISSING_GUIDE,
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
            guide: MISSING_GUIDE,
        };
    }
    if !extension_loaded {
        return SetupStep {
            gap: SetupGap::Extension,
            screen: CHROME_EXTENSIONS_URL,
            guide: UNFINISHED_GUIDE,
        };
    }
    if !host_registered {
        return SetupStep {
            gap: SetupGap::Host,
            screen: CHROME_HOST_SCREEN,
            guide: UNFINISHED_GUIDE,
        };
    }
    SetupStep {
        gap: SetupGap::Ready,
        screen: "",
        guide: READY_GUIDE,
    }
}

/// Screens the one setup action opens. Sovra installs Chrome, loads the helper
/// and writes the connection, so every gap opens nothing.
pub fn setup_screens(step: SetupStep, helper_folder: &str) -> Vec<String> {
    screens_for(step.gap, step.screen, helper_folder)
}

/// Same decision as [`setup_screens`] for a step whose screen is an owned string.
pub fn screens_for(gap: SetupGap, _screen: &str, _helper_folder: &str) -> Vec<String> {
    match gap {
        SetupGap::Chrome | SetupGap::Extension | SetupGap::Host | SetupGap::Ready => Vec::new(),
    }
}

/// One request from the window: install Chrome, the helper and the connection.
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
    Fill {
        field: String,
        text: String,
        /// Press Enter afterwards, as a person does in a search box.
        submit: bool,
    },
    Scroll(String),
    Stop,
}

pub type ChromeFuture = std::pin::Pin<Box<dyn Future<Output = Result<String, String>> + Send>>;

/// The runtime's bridge to the visible Chrome window.
pub trait ChromeControl: Send + Sync + std::fmt::Debug {
    fn perform(&self, action: ChromeAction) -> ChromeFuture;
}

/// Every sentence a person can see on the setup path.
pub fn setup_guides() -> &'static [&'static str] {
    &[
        UNFINISHED_GUIDE,
        MISSING_GUIDE,
        ELSEWHERE_GUIDE,
        READY_GUIDE,
    ]
}

/// What can stand right before a web address, and right behind it, without being part of it.
const OPENING: [char; 7] = ['(', '"', '\'', '<', '[', '“', '‘'];
const CLOSING: [char; 13] = [
    ',', '.', ')', '"', '\'', '>', ']', '”', '’', ';', ':', '!', '?',
];

/// The first web address a person wrote, ready to open. People write
/// `wikipedia.org`, not `https://wikipedia.org`.
pub fn web_address(text: &str) -> Option<String> {
    text.split_whitespace().find_map(|word| {
        let word = word.trim_start_matches(OPENING).trim_end_matches(CLOSING);
        let lower = word.to_lowercase();
        if let Some(rest) = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("http://"))
        {
            return (!rest.is_empty()).then(|| word.to_owned());
        }
        let host = lower.split(['/', '?', '#']).next().unwrap_or_default();
        is_site_name(host).then(|| format!("https://{word}"))
    })
}

/// Where a spoken step ends in a request.
const STEP_ENDS: &[&str] = &[" and ", " then ", ", ", ". ", "; ", "\n"];

/// The words to look for, when a request says "search for …" plainly. `None`
/// leaves the choice to the model.
pub fn asked_search(text: &str) -> Option<String> {
    words_after(
        text,
        "search for ",
        &[" in the ", " on the ", " using ", " to find "],
    )
}

/// The link or button a request names: "click the Travel category" gives
/// `Travel category`. Whether the page has it is for the caller to see.
pub fn asked_click(text: &str) -> Option<String> {
    let named = words_after(text, "click ", &[" to see ", " to open ", " to find "])?;
    let mut name = named.as_str();
    for filler in ["on ", "the "] {
        if let Some(start) = name.get(..filler.len())
            && start.eq_ignore_ascii_case(filler)
        {
            name = &name[filler.len()..];
        }
    }
    let name = trim_words(name);
    (!name.is_empty()).then(|| name.to_owned())
}

/// `down` or `up` when the request says to scroll.
pub fn asked_scroll(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("scroll up") || lower.contains("scroll back up") {
        Some("up")
    } else if lower.contains("scroll down") || lower.contains("scroll further") {
        Some("down")
    } else {
        None
    }
}

/// "Click Books and search for tea", and not "search for tea, click Books".
pub fn clicks_before_searching(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    match (lower.find("click "), lower.find("search for ")) {
        (Some(click), Some(search)) => click < search,
        (click, _) => click.is_some(),
    }
}

/// True when `label`, as the page shows it, is what the person called `name`:
/// "Travel category" is the link `Travel`.
pub fn is_called(label: &str, name: &str) -> bool {
    let label = trim_words(label).to_lowercase();
    let name = trim_words(name).to_lowercase();
    if label.is_empty() {
        return false;
    }
    label == name
        || name.rsplit_once(' ').is_some_and(|(start, kind)| {
            trim_words(start) == label
                && matches!(
                    kind,
                    "link" | "button" | "category" | "tab" | "section" | "menu" | "page" | "option"
                )
        })
}

fn words_after(text: &str, start: &str, ends: &[&str]) -> Option<String> {
    let begin = text.to_ascii_lowercase().find(start)? + start.len();
    let rest = &text[begin..];
    let lower = rest.to_ascii_lowercase();
    let end = STEP_ENDS
        .iter()
        .chain(ends)
        .filter_map(|end| lower.find(end))
        .min()
        .unwrap_or(rest.len());
    let words = trim_words(&rest[..end]);
    (!words.is_empty() && words.len() <= 200).then(|| words.to_owned())
}

fn trim_words(words: &str) -> &str {
    words.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | '.' | '?' | '!')
    })
}

/// A name like `bbc.co.uk`, and not a file like `main.rs` or `notes.md`.
fn is_site_name(host: &str) -> bool {
    const ENDINGS: &[&str] = &[
        "com", "org", "net", "edu", "gov", "mil", "int", "info", "biz", "app", "dev", "news",
        "shop", "store", "online", "site", "blog", "tech", "cloud", "museum", "travel", "xyz",
    ];
    const FILE_ENDINGS: &[&str] = &[
        "cc", "cs", "db", "gz", "hs", "js", "md", "pl", "ps", "py", "rb", "rs", "sh", "so", "ts",
        "vb",
    ];
    let labels: Vec<&str> = host.split('.').collect();
    let [first, .., last] = labels.as_slice() else {
        return false;
    };
    let named = labels.iter().all(|label| {
        !label.is_empty()
            && label.chars().all(|c| c.is_alphanumeric() || c == '-')
            && !label.starts_with('-')
    });
    let country = last.len() == 2
        && last.chars().all(|c| c.is_ascii_alphabetic())
        && (!FILE_ENDINGS.contains(last) || *first == "www");
    named && (ENDINGS.contains(last) || country)
}

/// Words that ask to go to an address.
const GOING: &[&str] = &[
    "open", "go", "visit", "browse", "read", "look", "check", "show", "load", "navigate",
];

/// Whether a request starts with opening a page: "Open bbc.com and …", "Please go to …".
/// An address further on can be about anything, such as who an email came from.
pub(crate) fn begins_with_a_page(text: &str) -> bool {
    let lower = text.to_lowercase();
    let mut words = (lower.split_whitespace())
        .skip_while(|word| *word == "please")
        .take(3);
    words.next().is_some_and(|word| GOING.contains(&word))
        && words.any(|word| web_address(word).is_some())
}

/// "Open bbc.com" names a site and asks to go there.
fn opens_an_address(lower: &str) -> bool {
    web_address(lower).is_some()
        && lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| GOING.contains(&word))
}

fn is_complex_web_task(prompt: &str) -> bool {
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
    let lower = prompt.to_lowercase().replace('’', "'");
    let browsing = BROWSE.iter().any(|phrase| lower.contains(phrase));
    let web = WEB.iter().any(|cue| lower.contains(cue))
        || crate::web_search::is_explicit_web_search(&lower);
    (browsing && web) || opens_an_address(&lower)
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
    fn a_site_is_recognised_the_way_people_write_it() {
        for (text, address) in [
            ("go to en.wikipedia.org, search", "https://en.wikipedia.org"),
            (
                "Open https://example.com/A?b=C.",
                "https://example.com/A?b=C",
            ),
            ("what is on (bbc.co.uk/news)?", "https://bbc.co.uk/news"),
            ("look at www.gov.ae", "https://www.gov.ae"),
        ] {
            assert_eq!(web_address(text).as_deref(), Some(address), "{text}");
        }
        for text in [
            "open main.rs and notes.md",
            "read report.pdf",
            "write to sam@example.com",
            "e.g. this one",
            "version 1.2.30",
            "open the library website",
        ] {
            assert_eq!(web_address(text), None, "{text}");
        }
        for prompt in [
            "Open https://news.ycombinator.com and tell me the headlines",
            "go to en.wikipedia.org, search for Burj Khalifa",
            "read bbc.com",
        ] {
            assert_eq!(
                route_web_request(prompt),
                Some(WebRoute::ChromeHelper),
                "{prompt}"
            );
        }
        assert_eq!(route_web_request("open main.rs and fix it"), None);
    }

    #[test]
    fn plain_search_words_are_found_and_nothing_is_guessed() {
        for (text, words) in [
            (
                "go to en.wikipedia.org, search for Burj Khalifa in the search box, and tell me",
                "Burj Khalifa",
            ),
            (
                "Open bbc.com and Search for \"solar power\" then read",
                "solar power",
            ),
            ("on wikipedia.org search for برج خليفة", "برج خليفة"),
        ] {
            assert_eq!(asked_search(text).as_deref(), Some(words), "{text}");
        }
        assert_eq!(asked_search("open bbc.com and read the headlines"), None);
        assert_eq!(asked_search("open bbc.com and search for "), None);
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
                plain_guide(guide);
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
        assert_eq!(ready.screen, "");
        assert_eq!(setup_screens(chrome, "/helper"), Vec::<String>::new());
        assert_eq!(setup_screens(extension, "/helper"), Vec::<String>::new());
        assert_eq!(setup_screens(host, "/helper"), Vec::<String>::new());
        assert_eq!(setup_screens(ready, "/helper"), Vec::<String>::new());

        for guide in setup_guides() {
            plain_guide(guide);
        }
    }

    fn plain_guide(guide: &str) {
        let lower = guide.to_lowercase();
        assert!(!lower.contains("git clone"), "{guide}");
        assert!(!lower.contains("uv"), "{guide}");
        assert!(!lower.contains("mcpservers"), "{guide}");
        assert!(!lower.contains("developer mode"), "{guide}");
        assert!(!lower.contains("paste"), "{guide}");
        assert!(!lower.contains("download"), "{guide}");
        assert!(!lower.contains("load unpacked"), "{guide}");
        assert!(!lower.contains("switch"), "{guide}");
        assert!(!lower.contains("set up chrome"), "{guide}");
        assert_ne!(guide, "");
    }

    #[test]
    fn a_follow_up_stays_with_the_open_page() {
        let opened = "Open books.toscrape.com and click the Travel category";
        let click = "now click the first book and tell me its UPC code";
        assert!(continues_in_chrome(click, [opened]));
        assert!(continues_in_chrome("scroll down", [click, opened]));
        assert!(continues_in_chrome(
            "what else does the page say?",
            [opened]
        ));
        assert!(!continues_in_chrome(click, []));
        assert!(!continues_in_chrome("Thanks! Write me a poem", [opened]));
        assert!(!continues_in_chrome(click, ["Write me a poem", opened]));
        assert!(!continues_in_chrome(
            "search the web for that page",
            [opened]
        ));
    }

    #[test]
    fn the_person_asks_for_the_browser_by_its_name_or_with_an_address() {
        for (said, asked) in [
            ("Open bbc.co.uk and read me the headlines", Some(true)),
            ("bbc.co.uk", Some(true)),
            ("Look up opening hours in Chrome", Some(true)),
            ("use the browser for it", Some(true)),
            ("Not that one, open bbc.co.uk", Some(true)),
            ("Don't use my old browser, use Chrome", Some(true)),
            ("Don’t use Chrome for this", Some(false)),
            ("There is no need to open bbc.co.uk", Some(false)),
            ("Answer without the browser.", Some(false)),
            // An address that only stands in the words is not one to open.
            ("My shop is myshop.com, write me a slogan", None),
            ("Tell me about old bridges", None),
            ("What is the weather in Dubai?", None),
            ("Play it on the Chromecast", None),
            ("", None),
        ] {
            assert_eq!(asks_for_the_browser(said), asked, "{said}");
        }
    }

    #[test]
    fn only_the_persons_own_words_open_the_window_and_only_for_what_follows_from_them() {
        const OPEN: (&str, bool) = ("Open bbc.co.uk and read me the headlines", true);
        let typed = |text| (text, true);
        let pressed = |text| (text, false);
        for allowed in [
            vec![OPEN],
            vec![typed("What does it say about the bridge?"), OPEN],
            // The helper asked which one, and the person pressed its answer.
            vec![pressed("Sport"), OPEN],
            vec![typed("the second"), pressed("Sport"), OPEN],
            vec![
                typed("What does it say?"),
                typed("scroll down"),
                typed("click the next one"),
                typed("go back"),
                OPEN,
            ],
        ] {
            assert!(asked_for_chrome(allowed.clone()), "{allowed:?}");
        }
        for refused in [
            vec![],
            vec![typed("Tell me about old bridges")],
            vec![pressed("Open bbc.co.uk in Chrome")],
            vec![typed("scroll down"), pressed("Open bbc.co.uk in Chrome")],
            // A search of its own, typed or pressed.
            vec![typed("What is the weather in Dubai?"), OPEN],
            vec![pressed("Search the web for cheap flights"), OPEN],
            vec![typed("and tomorrow"), typed("Dubai weather"), OPEN],
            vec![typed("Don't use Chrome"), OPEN],
            vec![typed("and now?"), typed("Don't use Chrome"), OPEN],
            // Long ago, and about something else since.
            vec![
                typed("shorter"),
                typed("nicer"),
                typed("Write a poem"),
                OPEN,
            ],
        ] {
            assert!(!asked_for_chrome(refused.clone()), "{refused:?}");
        }
    }

    #[test]
    fn nobody_watches_a_task_and_with_web_search_on_nothing_changes() {
        let said = |text: &str, typed| {
            let mut message = crate::ChatMessage::user("q", text, "");
            message.typed = typed;
            crate::ConversationContext::before_current_turn(&[message])
        };
        let (asked, not_asked) = (said("Open bbc.co.uk", true), said("Open bbc.co.uk", false));
        for runs_by_itself in [true, false] {
            for context in [None, Some(&asked), Some(&not_asked)] {
                assert!(may_use_chrome(true, runs_by_itself, context));
            }
        }
        assert!(may_use_chrome(false, false, Some(&asked)));
        assert!(!may_use_chrome(false, false, Some(&not_asked)));
        assert!(!may_use_chrome(false, false, None));
        assert!(!may_use_chrome(false, true, Some(&asked)));
        assert!(!may_use_chrome(false, true, None));
    }

    #[test]
    fn a_page_is_fetched_for_nobody_but_the_person_who_typed_its_address() {
        const PAGE: &str = "https://example.com/Prices?day=1";
        let allowed = |typed: &[&str], address: &str| {
            let typed = typed.iter().map(|text| (*text).to_owned()).collect();
            PagesToFetch::Typed(typed).refusal(address).is_none()
        };
        for typed in [
            vec!["Add https://example.com/Prices?day=1 to my notebook"],
            vec!["Add example.com/Prices?day=1, please"],
            vec!["Put these in: (http://Example.com/Prices?day=1)."],
            vec!["Not that one, add example.com/Prices?day=1"],
            vec!["Add example.com/Prices?day=1", "The first notebook"],
        ] {
            assert!(allowed(&typed, PAGE), "{typed:?}");
        }
        for typed in [
            vec![],
            vec!["Improve my notebook"],
            vec!["Add example.com to my notebook"],
            vec!["Add example.com/prices?day=1"],
            vec!["Add example.com/Prices?day=12"],
            vec!["Add example.org/Prices?day=1"],
            vec!["Don’t add example.com/Prices?day=1"],
            vec![
                "Add example.com/Prices?day=1",
                "No, don't add example.com/Prices?day=1",
            ],
        ] {
            assert!(!allowed(&typed, PAGE), "{typed:?}");
        }
        // The AI gets no word of its own into it.
        let typed = ["Add example.com and en.wikipedia.org/wiki/Cat_(film) to my notebook"];
        for same in [
            "https://example.com",
            "https://EXAMPLE.com/",
            "https://en.wikipedia.org/wiki/Cat_(film)",
        ] {
            assert!(allowed(&typed, same), "{same}");
        }
        for other in [
            "https://example.com/the-door-code",
            "https://example.com?the-door-code",
            "https://example.com#the-door-code",
            "https://example.com!!!",
            "https://the-door-code.example.com",
            "https://example.com:444",
            "https://example.co",
            "https://en.wikipedia.org",
            // Words that are no address.
            "https://notebook",
            "https://",
            "",
        ] {
            assert!(!allowed(&typed, other), "{other}");
        }
    }

    #[test]
    fn a_task_has_no_page_fetched_and_with_web_search_on_nothing_changes() {
        const PAGE: &str = "https://example.com/prices";
        let said = |typed| {
            let mut message = crate::ChatMessage::user("q", "Add example.com/prices", "");
            message.typed = typed;
            crate::ConversationContext::before_current_turn(&[message])
        };
        let (typed, pressed) = (said(true), said(false));
        for runs_by_itself in [true, false] {
            for context in [None, Some(&typed), Some(&pressed)] {
                let on = PagesToFetch::now(true, runs_by_itself, context);
                assert_eq!(on.refusal(PAGE), None);
            }
        }
        let off = |by_itself, context| PagesToFetch::now(false, by_itself, context).refusal(PAGE);
        assert_eq!(off(false, Some(&typed)), None);
        for why in [
            off(false, Some(&pressed)),
            off(false, None),
            off(true, Some(&typed)),
            off(true, None),
        ] {
            let why = why.expect("a reason");
            assert!(why.starts_with("Web search is off"), "{why}");
            assert!(why.contains("Settings under Memory & tools"), "{why}");
        }
    }

    /// `/browse-the-web cheap flights` sends "cheap flights".
    #[test]
    fn the_shortcut_for_the_browser_says_so_when_web_search_is_off() {
        let flights = "find cheap flights to Rome";
        assert_eq!(browse_request(flights, true), flights);
        let off = browse_request(flights, false);
        assert_eq!(off, "In Chrome: find cheap flights to Rome");
        assert!(asked_for_chrome([(off.as_str(), true)]));
        assert_eq!(route_web_request(&off), Some(WebRoute::ChromeHelper));
        for already in ["open bbc.co.uk", "flights, in Chrome"] {
            assert_eq!(browse_request(already, false), already);
        }
    }

    #[test]
    fn a_named_link_is_taken_from_the_request() {
        let travel = "Open books.toscrape.com, click the Travel category, and tell me the prices";
        assert_eq!(asked_click(travel).as_deref(), Some("Travel category"));
        assert_eq!(
            asked_click("Click on “Log in” to see my page").as_deref(),
            Some("Log in")
        );
        assert_eq!(asked_click("read the page"), None);
        assert!(is_called("Travel", "Travel category"));
        assert!(is_called("Log in", "log in button"));
        assert!(!is_called("Travel insurance", "Travel category"));
        assert!(!is_called("", "link"));
        assert_eq!(asked_scroll("Scroll down and read on"), Some("down"));
        assert_eq!(asked_scroll("scroll back up"), Some("up"));
        assert_eq!(asked_scroll("read the scroll"), None);
        assert!(clicks_before_searching("click Books and search for tea"));
        assert!(!clicks_before_searching("search for tea, click Books"));
    }
}
