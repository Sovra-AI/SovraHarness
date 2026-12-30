//! The apps Sovra knows the official MCP address of.
//!
//! Anybody can put up a server and call it "Notion", and a search for one finds
//! servers of other people first. So Sovra never connects to an address that a
//! search or an AI came up with. It uses one from this list, or one the person
//! gives. An app's name, wherever it comes from, is only ever looked up here.
//!
//! Every row was checked on 27 December 2026 in two ways: the address answers as an
//! MCP server that signs a person in through their browser with nothing to set up
//! first, and a page of the company's own names that address
//! ([`KnownApp::page`]). A row without both does not belong here.

use super::check_service_address;

/// One app with an official MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownApp {
    /// The app's name as its maker writes it.
    pub name: &'static str,
    /// What it is for, to go after the name: "notes, documents and task lists".
    pub about: &'static str,
    /// The official address, exactly.
    pub address: &'static str,
    /// The page of the company's own that names the address.
    pub page: &'static str,
    /// The name is an ordinary word too ("linear", "square"), so in a sentence it
    /// counts only as the app's maker writes it.
    ordinary_word: bool,
}

const fn app(
    name: &'static str,
    about: &'static str,
    address: &'static str,
    page: &'static str,
) -> KnownApp {
    KnownApp {
        name,
        about,
        address,
        page,
        ordinary_word: false,
    }
}

impl KnownApp {
    const fn also_a_word(mut self) -> Self {
        self.ordinary_word = true;
        self
    }

    /// Whether `sentence` names this app.
    fn is_in(&self, sentence: &str) -> bool {
        let folded;
        let (sentence, name) = if self.ordinary_word {
            (sentence, self.name.to_owned())
        } else {
            folded = sentence.to_lowercase();
            (folded.as_str(), self.name.to_lowercase())
        };
        sentence.match_indices(&name).any(|(at, _)| {
            let before = sentence[..at].chars().next_back();
            let after = sentence[at + name.len()..].chars().next();
            let ends = |letter: Option<char>| letter.is_none_or(|letter| !letter.is_alphanumeric());
            // People write "my notion" for the app, and "a notion of" for an idea.
            let next = sentence[at + name.len()..].split_whitespace().next();
            let is_an_idea = matches!(next, Some("of" | "that"));
            ends(before) && ends(after) && !is_an_idea
        })
    }
}

/// Every app Sovra can connect by its name, in the order of the names.
pub const KNOWN_APPS: &[KnownApp] = &[
    app(
        "Airtable",
        "tables and lists",
        "https://mcp.airtable.com/mcp",
        "https://support.airtable.com/docs/using-the-airtable-mcp-server",
    ),
    app(
        "ClickUp",
        "tasks and projects",
        "https://mcp.clickup.com/mcp",
        "https://developer.clickup.com/docs/connect-an-ai-assistant-to-clickups-mcp-server",
    ),
    app(
        "Dropbox",
        "files kept online",
        "https://mcp.dropbox.com/mcp",
        "https://help.dropbox.com/integrations/connect-dropbox-mcp-server",
    ),
    app(
        "Figma",
        "designs",
        "https://mcp.figma.com/mcp",
        "https://developers.figma.com/docs/figma-mcp-server/remote-server-installation/",
    ),
    app(
        "Intercom",
        "messages with customers",
        "https://mcp.intercom.com/mcp",
        "https://developers.intercom.com/docs/guides/mcp",
    )
    .also_a_word(),
    app(
        "Linear",
        "issues and projects",
        "https://mcp.linear.app/mcp",
        "https://linear.app/docs/mcp",
    )
    .also_a_word(),
    app(
        "Miro",
        "shared boards",
        "https://mcp.miro.com/",
        "https://developers.miro.com/docs/connecting-to-miro-mcp",
    ),
    // Never by "Monday" alone, which is a day.
    app(
        "monday.com",
        "tasks and projects",
        "https://mcp.monday.com/mcp",
        "https://github.com/mondaycom/mcp",
    ),
    app(
        "Neon",
        "databases",
        "https://mcp.neon.tech/mcp",
        "https://neon.com/docs/ai/neon-mcp-server",
    )
    .also_a_word(),
    app(
        "Notion",
        "notes, documents and task lists",
        "https://mcp.notion.com/mcp",
        "https://developers.notion.com/guides/mcp/get-started-with-mcp",
    ),
    app(
        "PayPal",
        "payments and invoices",
        "https://mcp.paypal.com/mcp",
        "https://developer.paypal.com/tools/mcp-server/",
    ),
    app(
        "Sentry",
        "errors in software",
        "https://mcp.sentry.dev/mcp",
        "https://docs.sentry.io/product/sentry-mcp/",
    )
    .also_a_word(),
    app(
        "Square",
        "sales and payments",
        "https://mcp.squareup.com/mcp",
        "https://developer.squareup.com/docs/mcp",
    )
    .also_a_word(),
    app(
        "Stripe",
        "payments and invoices",
        "https://mcp.stripe.com/",
        "https://docs.stripe.com/mcp",
    )
    .also_a_word(),
    app(
        "Supabase",
        "databases",
        "https://mcp.supabase.com/mcp",
        "https://supabase.com/docs/guides/getting-started/mcp",
    ),
    app(
        "Todoist",
        "to-do lists",
        "https://ai.todoist.net/mcp",
        "https://developer.todoist.com/api/v1/",
    ),
    app(
        "Vercel",
        "websites",
        "https://mcp.vercel.com/",
        "https://vercel.com/docs/mcp/vercel-mcp",
    ),
    app(
        "Webflow",
        "websites",
        "https://mcp.webflow.com/mcp",
        "https://developers.webflow.com/mcp/reference/getting-started",
    ),
];

/// The app of exactly this name, in capitals or not. This is how a name an AI or a
/// workflow gives becomes an address, and there is no other way.
pub fn app_named(name: &str) -> Option<&'static KnownApp> {
    let name = name.trim();
    KNOWN_APPS
        .iter()
        .find(|app| app.name.eq_ignore_ascii_case(name))
}

/// The app whose official address this is. An address that only looks like one is
/// nobody's.
pub fn app_at(address: &str) -> Option<&'static KnownApp> {
    let address = check_service_address(address).ok()?.url;
    KNOWN_APPS.iter().find(|app| app.address == address)
}

/// The apps `sentence` names, in the order of their names. A name that is an ordinary
/// word too counts only with its capital letter, so "linear growth" is no app. It may
/// still be wrong at the start of a sentence: use it to offer something, never to do it.
pub fn apps_in(sentence: &str) -> Vec<&'static KnownApp> {
    KNOWN_APPS
        .iter()
        .filter(|app| app.is_in(sentence))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_address_is_secure_whole_and_there_once() {
        let mut names: Vec<String> = Vec::new();
        for app in KNOWN_APPS {
            let checked = check_service_address(app.address).unwrap();
            assert_eq!(
                checked.url, app.address,
                "{} is not written whole",
                app.name
            );
            assert!(!checked.loopback && app.address.starts_with("https://"));
            assert!(app.page.starts_with("https://"), "{}", app.name);
            assert!(!app.about.ends_with('.') && !app.about.is_empty());
            assert_eq!(app_at(app.address), Some(app));
            assert_eq!(app_named(app.name), Some(app));
            names.push(app.name.to_lowercase());
        }
        let mut in_order = names.clone();
        in_order.sort();
        in_order.dedup();
        assert_eq!(names, in_order, "in the order of the names, each once");
    }

    #[test]
    fn an_address_that_only_looks_official_is_nobodys() {
        for address in [
            "https://mcp.notion.com.example.org/mcp",
            "https://mcp-notion.com/mcp",
            "https://mcp.notion.com/mcp?next=https://example.org",
            "https://mcp.notion.com/other",
            "http://mcp.notion.com/mcp",
            "https://server.smithery.ai/notion/mcp",
            "Notion",
        ] {
            assert_eq!(app_at(address), None, "{address}");
        }
        assert!(app_at(" https://MCP.notion.com/mcp ").is_some());
    }

    #[test]
    fn a_name_is_looked_up_whole() {
        assert_eq!(app_named(" notion ").unwrap().name, "Notion");
        for name in ["", "Notion MCP by somebody", "Not", "Monday", "my notion"] {
            assert_eq!(app_named(name), None, "{name}");
        }
    }

    #[test]
    fn a_sentence_names_an_app_and_an_ordinary_word_does_not() {
        let named = |sentence: &str| -> Vec<&str> {
            apps_in(sentence).iter().map(|app| app.name).collect()
        };
        assert_eq!(
            named("Every Monday check my Notion for tasks due this week."),
            ["Notion"]
        );
        assert_eq!(
            named("build the mcp to notion so I can use my notion"),
            ["Notion"]
        );
        assert_eq!(
            named("put it in todoist, then in Dropbox"),
            ["Dropbox", "Todoist"]
        );
        assert_eq!(named("the board on monday.com"), ["monday.com"]);
        for sentence in [
            "Every Monday at ten",
            "a notion of linear growth",
            "the notion that it rains",
            "square the number and look for a neon sign",
            "Notional value, Squares and Lineare Funktionen",
        ] {
            assert_eq!(named(sentence), Vec::<&str>::new(), "{sentence}");
        }
    }
}
