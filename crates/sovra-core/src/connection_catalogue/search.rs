//! Finding a link on the Connections page by what people call it.
//!
//! People type the thing they want, not Sovra's card title: "gmail", "outlook",
//! "photos", "ollama", the name they gave their own bucket. Each kind carries the
//! everyday words that lead to it, and each card the names of the person's own
//! links under it, so a search finds the card that does the job.

use super::{CatalogueCard, CatalogueKind, ConnectionCatalogue, UPCOMING, UpcomingCopy};
use crate::mcp::KNOWN_APPS;

impl CatalogueKind {
    /// Everyday words, product names and nicknames that lead to this card. Never
    /// shown, only searched, so they may name things the first screen does not.
    pub const fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::OnlineAi => &[
                "openrouter",
                "chatgpt",
                "gpt",
                "openai",
                "claude",
                "gemini",
                "mistral",
                "deepseek",
                "grok",
                "llama",
                "model",
                "cloud",
                "internet",
                "assistant",
            ],
            Self::LocalAi => &[
                "ollama",
                "offline",
                "private",
                "local",
                "free",
                "llama",
                "model",
                "laptop",
                "assistant",
            ],
            Self::CompatibleService => &[
                "openai",
                "anthropic",
                "claude",
                "lm studio",
                "lmstudio",
                "vllm",
                "llama.cpp",
                "gpt4all",
                "server",
                "model",
                "self-hosted",
            ],
            Self::WhatsApp => &["phone", "mobile", "message", "text", "chat", "sms"],
            Self::Telegram => &["phone", "mobile", "message", "chat", "bot"],
            Self::Google => &[
                "gmail",
                "email",
                "mail",
                "inbox",
                "calendar",
                "drive",
                "docs",
                "sheets",
                "slides",
                "contacts",
                "workspace",
                "account",
            ],
            Self::GitHub => &[
                "code",
                "coding",
                "programming",
                "software",
                "developer",
                "repository",
                "repo",
                "issues",
                "pull request",
                "git",
                "projects",
                "account",
            ],
            Self::Microsoft => &[
                "outlook",
                "hotmail",
                "email",
                "mail",
                "inbox",
                "onedrive",
                "teams",
                "calendar",
                "office",
                "word",
                "excel",
                "powerpoint",
                "sharepoint",
                "365",
                "account",
            ],
            Self::NotebookLm => &[
                "notebook",
                "notebooks",
                "notebooklm",
                "gemini notebook",
                "notes",
                "research",
                "sources",
                "podcast",
                "audio overview",
                "study guide",
                "summary",
                "google",
                "youtube",
                "pdf",
                "account",
            ],
            Self::Storage => &[
                "files",
                "folder",
                "bucket",
                "backup",
                "photos",
                "documents",
                "s3",
                "amazon",
                "aws",
                "r2",
                "cloudflare",
                "backblaze",
                "b2",
                "wasabi",
                "azure",
                "minio",
                "nextcloud",
                "owncloud",
                "webdav",
                "google cloud storage",
                "nas",
            ],
            Self::WebAddress => &[
                "mcp",
                "tools",
                "plugin",
                "extension",
                "add-on",
                "addon",
                "database",
                "server",
                "web address",
                "link",
                "integration",
            ],
        }
    }
}

/// One card a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueMatch {
    pub kind: CatalogueKind,
    /// The person's own link that matched, such as "Family photos", when the
    /// card's own words did not. Shown so they know why the card is there.
    pub because_of: Option<String>,
    /// The app that was looked for by name and can be connected under this card, such as
    /// "Notion". Shown for the same reason.
    pub app: Option<&'static str>,
}

impl ConnectionCatalogue {
    /// The cards matching `query`, in page order. Every word typed must match
    /// something about the card; a blank query matches every card.
    pub fn search(&self, query: &str) -> Vec<CatalogueMatch> {
        let words = words_of(query);
        self.cards
            .iter()
            .filter_map(|card| card_match(card, &words))
            .collect()
    }
}

/// The planned links matching `query`, by the same rules as the shipped cards.
pub fn search_upcoming(query: &str) -> Vec<&'static UpcomingCopy> {
    let words = words_of(query);
    UPCOMING
        .iter()
        .filter(|copy| {
            let mut own_words = words_of(copy.title);
            own_words.extend(words_of(copy.sentence));
            own_words.extend(words_of(copy.group.title()));
            own_words.extend(copy.keywords.iter().flat_map(|keyword| words_of(keyword)));
            words.iter().all(|word| finds(&own_words, word))
        })
        .collect()
}

fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn card_match(card: &CatalogueCard, words: &[String]) -> Option<CatalogueMatch> {
    let mut own_words = words_of(card.title);
    own_words.extend(words_of(card.sentence));
    own_words.extend(words_of(card.action));
    own_words.extend(words_of(card.kind.group().title()));
    for keyword in card.kind.keywords() {
        own_words.extend(words_of(keyword));
    }
    let mut app = None;
    if card.kind == CatalogueKind::WebAddress {
        // A person looks for Notion, and not for what Sovra reaches it through.
        app = KNOWN_APPS.iter().map(|known| known.name).find(|name| {
            let name = words_of(name);
            !words.is_empty() && words.iter().all(|word| finds(&name, word))
        });
        for known in KNOWN_APPS {
            own_words.extend(words_of(known.name));
            own_words.extend(words_of(known.about));
        }
    }
    if words.iter().all(|word| finds(&own_words, word)) {
        return Some(CatalogueMatch {
            kind: card.kind,
            because_of: None,
            app,
        });
    }
    // A name the person gave counts together with the card's own words, so
    // "photos bucket" finds the bucket named "Family photos".
    card.names.iter().find_map(|name| {
        let name_words = words_of(name);
        let named = words.iter().any(|word| finds(&name_words, word));
        let all = words
            .iter()
            .all(|word| finds(&name_words, word) || finds(&own_words, word));
        (named && all).then(|| CatalogueMatch {
            kind: card.kind,
            because_of: Some(name.clone()),
            app: None,
        })
    })
}

/// Words match from their start, so results narrow as the person types. Longer
/// typed words also match inside a word ("hub" finds GitHub).
fn finds(haystack: &[String], word: &str) -> bool {
    haystack.iter().any(|candidate| {
        candidate.starts_with(word) || (word.chars().count() >= 3 && candidate.contains(word))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection_catalogue::first_screen_asks_for_secret;

    fn kinds(catalogue: &ConnectionCatalogue, query: &str) -> Vec<CatalogueKind> {
        catalogue
            .search(query)
            .into_iter()
            .map(|found| found.kind)
            .collect()
    }

    #[test]
    fn a_blank_search_shows_every_card_in_page_order() {
        let catalogue = ConnectionCatalogue::fresh();
        assert_eq!(kinds(&catalogue, ""), CatalogueKind::ALL);
        assert_eq!(kinds(&catalogue, "   ,, "), CatalogueKind::ALL);
    }

    #[test]
    fn everyday_words_find_the_card_that_does_the_job() {
        let catalogue = ConnectionCatalogue::fresh();
        assert_eq!(kinds(&catalogue, "gmail"), [CatalogueKind::Google]);
        assert_eq!(kinds(&catalogue, "Outlook"), [CatalogueKind::Microsoft]);
        assert_eq!(kinds(&catalogue, "ollama"), [CatalogueKind::LocalAi]);
        assert_eq!(kinds(&catalogue, "nextcloud"), [CatalogueKind::Storage]);
        assert_eq!(kinds(&catalogue, "pull request"), [CatalogueKind::GitHub]);
        assert_eq!(kinds(&catalogue, "mcp"), [CatalogueKind::WebAddress]);
        assert_eq!(
            kinds(&catalogue, "email"),
            [CatalogueKind::Google, CatalogueKind::Microsoft]
        );
        assert_eq!(
            kinds(&catalogue, "phone"),
            [CatalogueKind::WhatsApp, CatalogueKind::Telegram]
        );
    }

    /// Regression, seen live: "Notion" found nothing on the page it is connected on.
    #[test]
    fn an_app_that_can_be_connected_is_found_by_its_name() {
        let catalogue = ConnectionCatalogue::fresh();
        for known in KNOWN_APPS {
            let found = catalogue.search(known.name);
            let card = found
                .iter()
                .find(|found| found.kind == CatalogueKind::WebAddress)
                .unwrap_or_else(|| panic!("{} is found", known.name));
            assert_eq!(card.app, Some(known.name));
        }
        // While it is typed, and by what it is for, without the name of one app.
        assert_eq!(catalogue.search("noti")[0].app, Some("Notion"));
        let found = catalogue.search("to-do lists");
        assert_eq!(found[0].kind, CatalogueKind::WebAddress);
        assert_eq!(found[0].app, None);
        assert!(catalogue.search("").iter().all(|found| found.app.is_none()));
    }

    #[test]
    fn planned_links_are_found_by_name_and_hidden_by_other_words() {
        let slugs = |query: &str| -> Vec<&str> {
            search_upcoming(query)
                .iter()
                .map(|copy| copy.slug)
                .collect()
        };
        assert_eq!(search_upcoming("").len(), UPCOMING.len());
        for query in ["azure", "Foundry", "azure ai foundry"] {
            assert_eq!(slugs(query), ["microsoft-foundry"], "{query}");
        }
        assert_eq!(slugs("gmail"), [] as [&str; 0]);
        assert_eq!(slugs("zebra"), [] as [&str; 0]);
    }

    #[test]
    fn results_narrow_while_typing_and_ignore_case_and_punctuation() {
        let catalogue = ConnectionCatalogue::fresh();
        let typed_g = kinds(&catalogue, "g").len();
        let typed_gi = kinds(&catalogue, "gi").len();
        assert!(typed_gi <= typed_g && typed_g < CatalogueKind::ALL.len());
        assert!(kinds(&catalogue, "gi").contains(&CatalogueKind::GitHub));
        assert_eq!(kinds(&catalogue, "GITHUB!"), [CatalogueKind::GitHub]);
        assert_eq!(kinds(&catalogue, "hub"), [CatalogueKind::GitHub]);
        assert_eq!(kinds(&catalogue, "whats"), [CatalogueKind::WhatsApp]);
    }

    #[test]
    fn every_word_must_match() {
        let catalogue = ConnectionCatalogue::fresh();
        assert_eq!(
            kinds(&catalogue, "email calendar outlook"),
            [CatalogueKind::Microsoft]
        );
        assert_eq!(kinds(&catalogue, "zebra"), Vec::<CatalogueKind>::new());
        assert_eq!(
            kinds(&catalogue, "gmail zebra"),
            Vec::<CatalogueKind>::new()
        );
    }

    #[test]
    fn the_persons_own_link_names_find_their_card_and_say_so() {
        let mut catalogue = ConnectionCatalogue::fresh();
        catalogue.set_names(CatalogueKind::Storage, vec!["Family pictures".into()]);
        catalogue.set_names(CatalogueKind::WebAddress, vec!["Shop stock list".into()]);
        let found = catalogue.search("family");
        assert_eq!(
            found,
            [CatalogueMatch {
                kind: CatalogueKind::Storage,
                because_of: Some("Family pictures".into()),
                app: None,
            }]
        );
        // A name and the card's own words together.
        assert_eq!(
            kinds(&catalogue, "pictures bucket"),
            [CatalogueKind::Storage]
        );
        assert_eq!(kinds(&catalogue, "stock"), [CatalogueKind::WebAddress]);
        // The card's own words win, so nothing extra is shown.
        assert_eq!(catalogue.search("nextcloud")[0].because_of, None);
    }

    #[test]
    fn search_words_are_never_secrets_people_are_asked_for() {
        for kind in CatalogueKind::ALL {
            assert!(!kind.keywords().is_empty(), "{kind:?} has no keywords");
            for keyword in kind.keywords() {
                assert_eq!(keyword.to_lowercase(), *keyword);
                assert!(!first_screen_asks_for_secret(keyword), "{keyword}");
            }
        }
    }
}
