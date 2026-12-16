//! Deterministic routing for turns whose intent is plain.
//!
//! The orchestrator normally chooses a specialist by reading descriptions. When
//! the user (or a selected procedure) has already said which specialist to use,
//! or asks about something that can only be answered from current facts, that
//! choice must not depend on how well a model follows instructions: a small
//! model answers "what is the latest…" from stale memory. The adapter enforces
//! the specialist named here on the turn's first model call.

use crate::web_search::{WEB_SEARCH_AGENT_ID, is_explicit_web_search, refuses_web_search};

/// Words that only current facts can answer, wherever they appear. Matched as whole
/// words.
const CURRENT_FACT_WORDS: &[&str] = &["news", "headlines", "weather", "forecast", "election"];

/// Everyday words that mean current facts only inside a question that looks something
/// up: "how are you today?" and "remind me tomorrow" are not questions for the web.
const TIME_WORDS: &[&str] = &[
    "latest",
    "newest",
    "current",
    "currently",
    "today",
    "tonight",
    "yesterday",
    "tomorrow",
    "recent",
    "recently",
    "price",
    "prices",
    "score",
    "scores",
    "upcoming",
];

/// Words that open a question which looks something up.
const LOOKUP_WORDS: &[&str] = &[
    "what", "what's", "whats", "who", "who's", "when", "where", "which",
];

/// Words that make the message about this conversation, the person's own things, or
/// the meaning of a word. None of those is on the web.
const NOT_A_LOOKUP_WORDS: &[&str] = &[
    "i",
    "i'm",
    "i've",
    "i'll",
    "i'd",
    "my",
    "me",
    "we",
    "we've",
    "our",
    "you",
    "your",
    "told",
    "said",
    "remind",
    "schedule",
    "mean",
    "means",
    "meaning",
    "define",
    "definition",
    "explain",
];

/// Polite openings that say "you" or "me" without being about the conversation.
const POLITE_PHRASES: &[&[&str]] = &[
    &["can", "you"],
    &["could", "you"],
    &["would", "you"],
    &["will", "you"],
    &["do", "you", "know"],
    &["tell", "me"],
    &["show", "me"],
    &["give", "me"],
    &["find", "me"],
    &["let", "me", "know"],
];

/// Phrases that only current facts can answer.
const CURRENT_FACT_PHRASES: &[&str] = &[
    "this week",
    "this month",
    "this year",
    "right now",
    "opening hours",
    "open now",
    "exchange rate",
    "share price",
    "stock price",
    "who won",
    "release date",
];

/// The specialist this turn must consult before answering, if any.
///
/// A procedure that requests a specialist wins; otherwise explicit wording
/// ("search the web for…") or a question about current facts selects the
/// search helper. Only specialists actually offered this turn are returned, so
/// a switched-off capability is never forced.
pub fn required_delegate<'a>(
    latest_user_text: &str,
    offered: &[&'a str],
    procedure_requests: Option<&str>,
) -> Option<&'a str> {
    let wanted = procedure_requests.or_else(|| {
        let words: Vec<_> = latest_user_text
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_lowercase)
            .collect();
        let messaging = words
            .iter()
            .any(|w| matches!(w.as_str(), "whatsapp" | "telegram"))
            && words.iter().any(|w| {
                matches!(
                    w.as_str(),
                    "send" | "read" | "chat" | "chats" | "messages" | "connected" | "connection"
                )
            });
        if messaging
            && !is_explicit_web_search(latest_user_text)
            && offered.contains(&"CommunicationsAgent")
        {
            return Some("CommunicationsAgent");
        }
        // "Remind me to check the weather tomorrow" is a job for the reminder helper;
        // forcing a search would mean no reminder is made.
        let reminder = offered.contains(&"SchedulerAgent")
            && words
                .iter()
                .any(|w| matches!(w.as_str(), "remind" | "reminder" | "schedule"));
        // "Do not search the web" is an instruction, not a search request.
        // A complex browse uses the visible Chrome helper when that tool is
        // offered. A short lookup stays on the keyless search helper.
        if !reminder
            && !refuses_web_search(latest_user_text)
            && offered.contains(&crate::chrome_helper::CHROME_HELPER_ID)
            && crate::chrome_helper::route_web_request(latest_user_text)
                == Some(crate::chrome_helper::WebRoute::ChromeHelper)
        {
            return Some(crate::chrome_helper::CHROME_HELPER_ID);
        }
        (!refuses_web_search(latest_user_text)
            && (is_explicit_web_search(latest_user_text)
                || (!reminder && needs_current_facts(latest_user_text))))
        .then_some(WEB_SEARCH_AGENT_ID)
    })?;
    offered.iter().copied().find(|tool| *tool == wanted)
}

/// True when the question asks about something that changes over time, so an
/// answer from a model's training data would be stale. Messages carrying code
/// are left to the orchestrator: "the current directory" is not news.
///
/// A word such as "news" or "weather" is enough. A word such as "today" or "price" is
/// not: it counts only in a question that looks something up and is not about the
/// conversation itself.
pub fn needs_current_facts(text: &str) -> bool {
    if text.contains("```") {
        return false;
    }
    let lower = text.to_lowercase().replace('’', "'");
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|word| !word.is_empty())
        .collect();
    let joined = words.join(" ");
    let has_phrase = |phrase: &str| format!(" {joined} ").contains(&format!(" {phrase} "));
    if words.iter().any(|word| CURRENT_FACT_WORDS.contains(word))
        || CURRENT_FACT_PHRASES.iter().any(|phrase| has_phrase(phrase))
    {
        return true;
    }
    if !words.iter().any(|word| TIME_WORDS.contains(word)) {
        return false;
    }
    let looks_up = lower.contains('?')
        || words.iter().any(|word| LOOKUP_WORDS.contains(word))
        || has_phrase("how much")
        || has_phrase("is there");
    looks_up && !about_the_conversation(&words)
}

/// True when the words left after polite openings ("can you tell me…") still speak of
/// the person, the assistant or what was said, or ask what a word means.
fn about_the_conversation(words: &[&str]) -> bool {
    let mut at = 0;
    while at < words.len() {
        let polite = POLITE_PHRASES
            .iter()
            .find(|phrase| words[at..].starts_with(phrase));
        if let Some(phrase) = polite {
            at += phrase.len();
            continue;
        }
        if NOT_A_LOOKUP_WORDS.contains(&words[at]) {
            return true;
        }
        at += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFERED: [&str; 2] = [WEB_SEARCH_AGENT_ID, "CodingAgent"];

    #[test]
    fn messaging_requests_consult_the_connected_helper_before_guessing_or_searching_the_web() {
        let offered = [WEB_SEARCH_AGENT_ID, "CommunicationsAgent"];
        for prompt in [
            "Send me a WhatsApp reminder",
            "Read my latest Telegram messages",
            "Is WhatsApp connected?",
        ] {
            assert_eq!(
                required_delegate(prompt, &offered, None),
                Some("CommunicationsAgent")
            );
        }
        assert_eq!(
            required_delegate("Send me a WhatsApp reminder", &[], None),
            None
        );
        assert_eq!(
            required_delegate(
                "Search the web for WhatsApp connection help",
                &offered,
                None
            ),
            Some(WEB_SEARCH_AGENT_ID)
        );
    }

    /// Regression (seen live): "Do not search the web. Quote…" was forced
    /// through the search helper with the sentence as its query, so the chat
    /// answered from a web search instead of from its own conversation.
    #[test]
    fn being_told_not_to_search_never_forces_the_search_helper() {
        for prompt in [
            "Do not search the web. Quote the first message I sent in this chat.",
            "don't google it, what is the latest thing I told you?",
            "Don’t search online — what price did you quote earlier?",
            "No need to search the internet, just summarise.",
            "Never search the web for this.",
        ] {
            assert_eq!(required_delegate(prompt, &OFFERED, None), None, "{prompt}");
        }
        for prompt in [
            "Search the web for the Rust site",
            "I don't know it, so search the web for the Rust site",
            "Please google it",
        ] {
            assert_eq!(
                required_delegate(prompt, &OFFERED, None),
                Some(WEB_SEARCH_AGENT_ID),
                "{prompt}"
            );
        }
    }

    #[test]
    fn explicit_web_wording_requires_the_search_helper() {
        assert_eq!(
            required_delegate("Search the web for the Rust site", &OFFERED, None),
            Some(WEB_SEARCH_AGENT_ID)
        );
        assert_eq!(required_delegate("hello", &OFFERED, None), None);
    }

    #[test]
    fn questions_about_current_facts_require_the_search_helper() {
        for question in [
            "What is the latest stable release of Rust?",
            "Any news about the election?",
            "What's the weather in Dubai tomorrow?",
            "Library opening hours on Saturday",
            "Who won the match last night? Who won!",
            "What is the price of gold right now",
        ] {
            assert_eq!(
                required_delegate(question, &OFFERED, None),
                Some(WEB_SEARCH_AGENT_ID),
                "{question}"
            );
        }
        for question in [
            "Explain ownership in Rust",
            "Write a poem about the sea",
            "hello",
            "Why does this fail?\n```rust\nlet current = dir();\n```",
            "Keep the currency field",
        ] {
            assert_eq!(
                required_delegate(question, &OFFERED, None),
                None,
                "{question}"
            );
        }
    }

    /// Regression: any message holding "today", "tomorrow", "current" or "price" was
    /// sent to the search helper, replacing a greeting or a reminder with a web search.
    #[test]
    fn everyday_time_words_alone_do_not_force_a_web_search() {
        for prompt in [
            "Good morning, how are you today?",
            "Remind me tomorrow to call mum",
            "What did I tell you yesterday?",
            "Summarise what we decided today",
            "Explain how alternating current works",
            "What does a credit score mean?",
            "What is my current plan?",
            "The price was fine, thanks",
        ] {
            assert_eq!(required_delegate(prompt, &OFFERED, None), None, "{prompt}");
        }
        for question in [
            "What is the latest stable release of Rust?",
            "What is the price of gold right now",
            "What's the current price of bitcoin?",
            "Can you tell me the current price of bitcoin?",
            "Who is the current prime minister of Japan?",
            "Is the museum open today?",
            "How much is a train ticket to Leeds today",
        ] {
            assert_eq!(
                required_delegate(question, &OFFERED, None),
                Some(WEB_SEARCH_AGENT_ID),
                "{question}"
            );
        }
    }

    #[test]
    fn a_reminder_goes_to_the_reminder_helper_not_the_web() {
        let offered = [WEB_SEARCH_AGENT_ID, "SchedulerAgent"];
        for prompt in [
            "Remind me to check the weather tomorrow",
            "Schedule the news summary for 8am",
        ] {
            assert_eq!(required_delegate(prompt, &offered, None), None, "{prompt}");
        }
        // Without the reminder helper the weather question is still looked up.
        assert_eq!(
            required_delegate("Remind me to check the weather tomorrow", &OFFERED, None),
            Some(WEB_SEARCH_AGENT_ID)
        );
        assert_eq!(
            required_delegate("Search the web for a reminder app", &offered, None),
            Some(WEB_SEARCH_AGENT_ID)
        );
    }

    #[test]
    fn a_procedure_wins_and_switched_off_helpers_are_never_forced() {
        assert_eq!(
            required_delegate("search the web for x", &OFFERED, Some("CodingAgent")),
            Some("CodingAgent")
        );
        assert_eq!(
            required_delegate("What is the latest Rust?", &["CodingAgent"], None),
            None
        );
        assert_eq!(
            required_delegate("anything", &OFFERED, Some("GitHubAgent")),
            None
        );
    }

    #[test]
    fn a_complex_web_request_selects_chrome_and_a_lookup_stays_keyless() {
        use crate::chrome_helper::{
            CHROME_EXTENSIONS_URL, CHROME_HELPER_ID, CHROME_HOST_SCREEN, CHROME_INSTALL_URL,
            SetupGap, next_setup_step, route_web_request, setup_guides, setup_screens,
        };

        let offered = [WEB_SEARCH_AGENT_ID, CHROME_HELPER_ID, "CodingAgent"];
        for prompt in [
            "Open the library website, search for botany, and tell me what the first result says.",
            "Go to their website and follow the link to opening hours.",
            "Compare the prices across the sites and read each page.",
        ] {
            assert_eq!(
                route_web_request(prompt),
                Some(crate::chrome_helper::WebRoute::ChromeHelper),
                "{prompt}"
            );
            assert_eq!(
                required_delegate(prompt, &offered, None),
                Some(CHROME_HELPER_ID),
                "{prompt}"
            );
        }
        for prompt in [
            "What's the weather in Paris today?",
            "search the web for rust release notes",
        ] {
            assert_eq!(
                required_delegate(prompt, &offered, None),
                Some(WEB_SEARCH_AGENT_ID),
                "{prompt}"
            );
            assert_eq!(
                required_delegate(prompt, &OFFERED, None),
                Some(WEB_SEARCH_AGENT_ID),
                "{prompt}"
            );
        }
        assert_eq!(
            required_delegate("debug this rust code", &offered, None),
            None
        );
        assert_eq!(
            required_delegate("Open the folder on my computer", &offered, None),
            None
        );

        let chrome = next_setup_step(false, false, false);
        assert_eq!(chrome.gap, SetupGap::Chrome);
        assert_eq!(chrome.screen, CHROME_INSTALL_URL);
        assert_eq!(setup_screens(chrome, "/helper"), Vec::<String>::new());

        let extension = next_setup_step(true, false, true);
        assert_eq!(extension.gap, SetupGap::Extension);
        assert_eq!(extension.screen, CHROME_EXTENSIONS_URL);
        assert_eq!(setup_screens(extension, "/helper"), Vec::<String>::new());

        let host = next_setup_step(true, true, false);
        assert_eq!(host.gap, SetupGap::Host);
        assert_eq!(host.screen, CHROME_HOST_SCREEN);
        assert_eq!(setup_screens(host, "/helper"), Vec::<String>::new());

        let ready = next_setup_step(true, true, true);
        assert_eq!(ready.gap, SetupGap::Ready);
        assert_eq!(setup_screens(ready, "/helper"), Vec::<String>::new());

        for guide in setup_guides() {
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
        }
    }
}
