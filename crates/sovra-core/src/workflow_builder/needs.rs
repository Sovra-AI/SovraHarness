//! What a plan or a message needs of the person's other apps.
//!
//! "Every Monday check my Notion for tasks due this week" needs Notion, and somebody who
//! never connected an app has to be told so, where they are and with one button. This
//! works out what is needed and how far it is, and nothing here is kept: it is worked out
//! again from what was said and from the connections as they are, whenever either changes.
//!
//! - An app is only ever looked up by its name: in Sovra's own list
//!   ([`crate::mcp::apps_in`]), among the connections the person has, and in a list of
//!   apps that are well known and have no address Sovra checked. A name nobody knows, and
//!   an address an AI wrote, is no app here.
//! - What is needed is offered, never done. The person presses the button.
//! - [`Needs::why_it_waits`] is the one rule for whether a plan can be built. The card
//!   reads it for its button, and the runtime before it takes the press.

use std::collections::BTreeSet;

use crate::mcp::{KnownApp, McpPhase, McpService, ToolStanding, app_at, app_named, apps_in};
use crate::shown_words::visible;

/// The most apps one plan or message is taken to name.
const MAX_APPS: usize = 4;
/// The most of a connection's own name that is shown.
const MAX_NAME_CHARS: usize = 60;

/// An app many people have that Sovra has no checked address for. Naming one gets a plain
/// answer in place of a guess.
struct NotKnown {
    name: &'static str,
    /// The name is an ordinary word too, so it counts only as its maker writes it.
    ordinary_word: bool,
}

const fn not_known(name: &'static str) -> NotKnown {
    NotKnown {
        name,
        ordinary_word: false,
    }
}

const fn and_a_word(name: &'static str) -> NotKnown {
    NotKnown {
        name,
        ordinary_word: true,
    }
}

const NOT_KNOWN: [NotKnown; 34] = [
    not_known("Asana"),
    and_a_word("Basecamp"),
    not_known("Bitbucket"),
    and_a_word("Calendly"),
    and_a_word("Canva"),
    not_known("Confluence"),
    and_a_word("Discord"),
    not_known("Evernote"),
    not_known("GitHub"),
    not_known("GitLab"),
    not_known("Gmail"),
    not_known("Google Calendar"),
    not_known("Google Docs"),
    not_known("Google Drive"),
    not_known("Google Sheets"),
    not_known("HubSpot"),
    not_known("Jira"),
    not_known("Mailchimp"),
    not_known("Microsoft Teams"),
    not_known("Obsidian"),
    not_known("OneDrive"),
    and_a_word("Outlook"),
    not_known("Pipedrive"),
    not_known("QuickBooks"),
    not_known("Salesforce"),
    not_known("SharePoint"),
    not_known("Shopify"),
    and_a_word("Slack"),
    not_known("Smartsheet"),
    not_known("Trello"),
    not_known("WordPress"),
    not_known("Xero"),
    not_known("Zapier"),
    not_known("Zendesk"),
];

// ---------------------------------------------------------------------------
// Which apps are named
// ---------------------------------------------------------------------------

/// The words of `text`, without the marks around them. "Don't" is one word.
fn words(text: &str) -> Vec<String> {
    text.replace(['\'', '\u{2019}'], "")
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn lower(words: &[String]) -> Vec<String> {
    words.iter().map(|word| word.to_lowercase()).collect()
}

/// Where the words of `name` begin in `text`. With `as_written` its capitals count.
fn position(text: &[String], name: &str, as_written: bool) -> Option<usize> {
    let name = words(name);
    if name.is_empty() {
        return None;
    }
    let same = |one: &String, other: &String| {
        if as_written {
            one == other
        } else {
            one.to_lowercase() == other.to_lowercase()
        }
    };
    text.windows(name.len())
        .position(|here| here.iter().zip(&name).all(|(one, other)| same(one, other)))
}

/// `text` in the parts that say one thing each.
fn clauses(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', ';', '!', '?', '\n'])
        .flat_map(|part| part.split(". "))
        .flat_map(|part| part.split(" but "))
        .filter(|part| !part.trim().is_empty())
}

/// Whether the clause takes the app at `at` out: "without Notion", "leave Notion out".
fn takes_out(clause: &[String], at: usize) -> bool {
    let clause = lower(clause);
    let before = &clause[..at];
    let near = |back: usize| &before[at.saturating_sub(back)..];
    let has = |words: &[String], one: &str| words.iter().any(|word| word == one);
    let out_after = clause[at + 1..].iter().take(3).any(|word| word == "out");
    let not_used = near(5).windows(2).any(|pair| {
        ["not", "dont", "never", "stop"].contains(&pair[0].as_str())
            && ["use", "using", "connect", "include", "need", "open"].contains(&pair[1].as_str())
    });
    let one_for_another = near(4).windows(2).any(|pair| {
        matches!(
            (pair[0].as_str(), pair[1].as_str()),
            ("instead", "of") | ("rather", "than") | ("leave" | "take", "out")
        )
    });
    has(near(3), "without")
        || has(near(2), "except")
        || has(near(2), "skip")
        || has(near(2), "drop")
        || has(near(1), "no")
        || has(near(1), "not")
        || not_used
        || one_for_another
        || ((has(before, "leave") || has(before, "take")) && out_after)
}

/// The apps and connections that `clause` names, by their names.
fn named_in(clause: &str, services: &[McpService]) -> Vec<String> {
    let text = words(clause);
    // A connection of the person's own, as they call it. "Notion work" is that one, and
    // not every Notion there is.
    let own: Vec<&str> = services
        .iter()
        .map(|service| service.name.trim())
        .filter(|name| name.chars().any(char::is_uppercase))
        .filter(|name| app_named(name).is_none() && position(&text, name, true).is_some())
        .collect();
    let is_part_of_own = |name: &str| {
        own.iter()
            .any(|own| position(&words(own), name, false).is_some())
    };
    let known = apps_in(clause).into_iter().map(|app| app.name);
    let not_known = NOT_KNOWN
        .iter()
        .filter(|app| position(&text, app.name, app.ordinary_word).is_some())
        .map(|app| app.name);
    let mut found: Vec<(usize, String)> = known
        .chain(not_known)
        .filter(|name| !is_part_of_own(name))
        .chain(own.iter().copied())
        .map(|name| {
            let at = position(&text, name, false).unwrap_or_default();
            (at, name.to_owned())
        })
        .collect();
    found.sort();
    found.dedup();
    found.into_iter().map(|(_, name)| name).collect()
}

/// The apps that `said` names, in the order they come up, after the ones in `apps`. What
/// was said later counts: one that is to be left out is gone.
pub fn apps_said<'a>(
    mut apps: Vec<String>,
    said: impl IntoIterator<Item = &'a str>,
    services: &[McpService],
) -> Vec<String> {
    for clause in said.into_iter().flat_map(clauses) {
        let text = words(clause);
        for name in named_in(clause, services) {
            let at = position(&text, &name, false).unwrap_or_default();
            if takes_out(&text, at) {
                apps.retain(|app| *app != name);
            } else if !apps.contains(&name) && apps.len() < MAX_APPS {
                apps.push(name);
            }
        }
    }
    apps
}

/// Whether `text` sounds as if something is to be changed in `app`: "add it to my Notion
/// page". Only ever for a hint to the person.
fn changes_something_in(text: &str, app: &str) -> bool {
    const CHANGES: [&str; 17] = [
        "add", "append", "change", "create", "delete", "edit", "mark", "move", "post", "put",
        "remove", "rename", "save", "tick", "update", "upload", "write",
    ];
    clauses(text).any(|clause| {
        let text = lower(&words(clause));
        let Some(at) = position(&text, app, false) else {
            return false;
        };
        let (before, near) = (&text[..at], &text[at.saturating_sub(3)..at]);
        let is_there = |words: &[String], some: &[&str]| {
            words.iter().any(|word| some.contains(&word.as_str()))
        };
        let into = is_there(near, &["to", "into", "onto"]);
        is_there(near, &CHANGES)
            || (is_there(near, &["in", "on"]) && is_there(before, &CHANGES))
            || (into && (is_there(before, &CHANGES) || is_there(before, &["send", "copy"])))
    })
}

// ---------------------------------------------------------------------------
// What they need
// ---------------------------------------------------------------------------

/// Whether a workflow that does what `request` says has to wait for an app: one it names
/// (`apps`, by [`apps_said`]) that is not ready, or one for things that no computer holds by
/// itself, such as tasks or emails, while no app at all is ready.
pub fn waits_for_an_app(request: &str, apps: &[String], services: &[McpService]) -> bool {
    let none = BTreeSet::new();
    if Needs::of_plan(apps, &[], services, &none)
        .why_it_waits()
        .is_some()
    {
        return true;
    }
    let ready = |service: &McpService| state_of(service, &none) == NeedState::Ready;
    looks_into_an_app(request) && !services.iter().any(ready)
}

/// Whether `request` says to look at things that are kept in an app: "which tasks are due",
/// "my new emails". Being reminded or asked about them needs none.
fn looks_into_an_app(request: &str) -> bool {
    const THINGS: [&str; 19] = [
        "appointment",
        "appointments",
        "calendar",
        "email",
        "emails",
        "inbox",
        "issue",
        "issues",
        "mail",
        "mails",
        "meeting",
        "meetings",
        "task",
        "tasks",
        "ticket",
        "tickets",
        "to-dos",
        "todo",
        "todos",
    ];
    const LOOKS: [&str; 19] = [
        "all",
        "any",
        "check",
        "count",
        "due",
        "find",
        "list",
        "many",
        "new",
        "open",
        "overdue",
        "read",
        "show",
        "summarise",
        "summarize",
        "unread",
        "what",
        "whats",
        "which",
    ];
    /// "which of my open tasks" has words between.
    const NEAR: usize = 4;
    clauses(request).any(|clause| {
        let text = lower(&words(clause));
        let is = |word: &String, some: &[&str]| some.contains(&word.as_str());
        let for_the_person = text
            .windows(2)
            .any(|pair| is(&pair[0], &["ask", "remind"]) && pair[1] == "me");
        !for_the_person
            && text.iter().enumerate().any(|(at, word)| {
                is(word, &THINGS)
                    && text[at.saturating_sub(NEAR)..at]
                        .iter()
                        .any(|word| is(word, &LOOKS))
            })
    })
}

/// How far one app is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NeedState {
    /// Sovra knows where it is, and it is not connected.
    NotConnected(&'static KnownApp),
    /// It is not connected, and nobody checked an address for it.
    NoKnownAddress,
    Connecting,
    /// Its own sign-in page is open in the browser.
    InTheBrowser,
    /// It needs the person to sign in, and no page is open for that.
    SignIn,
    Paused,
    /// It needs something that is asked on the Connections page.
    MoreFromThePerson,
    /// It could not be connected, and this is why.
    Failed(String),
    /// It is connected and offers nothing a workflow could use.
    NothingThere,
    /// The person has not said that workflows may do anything there.
    MayDoNothing,
    /// They have, and the app changed what it can do since, so all of it waits to be
    /// looked at again.
    Changed,
    Ready,
}

/// One app that is needed, or one of several connections to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppNeed {
    /// The app that was named.
    pub app: String,
    /// What the person calls this connection, and the app's name before there is one.
    pub name: String,
    /// What the connection is saved under.
    pub service: Option<String>,
    /// Where it really is, when that is not the official address of the app.
    pub at: Option<String>,
    pub state: NeedState,
    /// What workflows may do there: look things up, and change things.
    pub look: bool,
    pub change: bool,
    /// It sounds as if something is to be changed there, and that is not allowed.
    pub wants_change: bool,
    /// How many of the things it can do are not what they were when the person said what
    /// workflows may do.
    pub changed: usize,
}

impl AppNeed {
    fn missing(app: &str, state: NeedState) -> Self {
        Self {
            app: app.to_owned(),
            name: app.to_owned(),
            service: None,
            at: None,
            state,
            look: false,
            change: false,
            wants_change: false,
            changed: 0,
        }
    }

    fn of(app: &str, service: &McpService, opened: &BTreeSet<String>) -> Self {
        let official = app_at(&service.address);
        let host = || match crate::mcp::check_service_address(&service.address) {
            Ok(address) => address.host,
            Err(_) => "a program on this computer".to_owned(),
        };
        let at = official.is_none().then(|| shown(&host()));
        Self {
            app: app.to_owned(),
            name: shown(&service.name),
            service: Some(service.id.clone()),
            at,
            state: state_of(service, opened),
            look: service.workflows.look,
            change: service.workflows.change,
            wants_change: false,
            changed: service.to_look_at_again().len(),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.state == NeedState::Ready
    }

    /// Whether the person can say here what workflows may do there. Saying it lets in what
    /// the app can do now, so with something in it that changed they have to look first.
    pub fn can_choose(&self) -> bool {
        matches!(self.state, NeedState::Ready | NeedState::MayDoNothing) && self.changed == 0
    }

    /// How far it is, as one plain sentence.
    pub fn words(&self) -> String {
        let name = &self.name;
        match &self.state {
            NeedState::NotConnected(_) => format!("{name} is not connected yet."),
            NeedState::NoKnownAddress => {
                format!("Sovra does not know an official connection for {name}.")
            }
            NeedState::Connecting => format!("Connecting to {name}…"),
            NeedState::InTheBrowser => format!("Finish signing in to {name} in your browser."),
            NeedState::SignIn => format!("{name} needs you to sign in."),
            NeedState::Paused => format!("{name} is paused."),
            NeedState::MoreFromThePerson => format!("{name} needs one more thing from you."),
            NeedState::Failed(why) if why.is_empty() => format!("{name} could not be connected."),
            NeedState::Failed(why) => format!("{name} could not be connected. {why}"),
            NeedState::NothingThere => {
                format!("{name} is connected, and offers nothing a workflow can use.")
            }
            NeedState::MayDoNothing => {
                format!("{name} is connected. Say what workflows may do there.")
            }
            NeedState::Changed => {
                format!("{name} changed what it can do. Look at it before a workflow uses it.")
            }
            NeedState::Ready => format!("{name} is connected."),
        }
    }

    /// What a plan waits for, to finish "Build it waits until …".
    fn waits_until(&self) -> String {
        let name = &self.name;
        match &self.state {
            NeedState::NotConnected(_)
            | NeedState::NoKnownAddress
            | NeedState::Connecting
            | NeedState::MoreFromThePerson
            | NeedState::Failed(_)
            | NeedState::NothingThere
            | NeedState::Ready => format!("{name} is connected"),
            NeedState::InTheBrowser | NeedState::SignIn => {
                format!("you have signed in to {name}")
            }
            NeedState::Paused => format!("{name} is on again"),
            NeedState::MayDoNothing => format!("you say what workflows may do in {name}"),
            NeedState::Changed => format!("you have looked at what changed in {name}"),
        }
    }
}

/// Somebody's own words, short and as they really are.
fn shown(text: &str) -> String {
    let start: String = text.trim().chars().take(MAX_NAME_CHARS).collect();
    visible(&start).into_owned()
}

fn state_of(service: &McpService, opened: &BTreeSet<String>) -> NeedState {
    if !service.enabled {
        return NeedState::Paused;
    }
    match service.phase {
        McpPhase::Connecting => NeedState::Connecting,
        McpPhase::NeedsSignIn if opened.contains(&service.id) => NeedState::InTheBrowser,
        McpPhase::NeedsSignIn => NeedState::SignIn,
        McpPhase::NeedsClientDetails | McpPhase::NeedsApproval => NeedState::MoreFromThePerson,
        // Saved, and nothing is under way: a press connects it.
        McpPhase::Saved => NeedState::Failed(String::new()),
        McpPhase::Failed => NeedState::Failed(visible(service.message.trim()).into_owned()),
        McpPhase::Connected if service.tools.is_empty() => NeedState::NothingThere,
        McpPhase::Connected => {
            let may_do_something = service.tools.iter().any(|tool| {
                matches!(
                    service.standing_in_workflows(&tool.name),
                    ToolStanding::Allowed(_)
                )
            });
            if may_do_something {
                NeedState::Ready
            } else if !service.to_look_at_again().is_empty() {
                NeedState::Changed
            } else {
                NeedState::MayDoNothing
            }
        }
    }
}

/// What a plan or a message needs, an app after the other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Needs(Vec<AppNeed>);

impl Needs {
    /// What a plan needs: the apps the person named when they asked for it (`said`, by
    /// [`apps_said`]), and those its lines name. `opened` are the connections whose own
    /// sign-in page is open in the browser.
    pub fn of_plan(
        said: &[String],
        lines: &[&str],
        services: &[McpService],
        opened: &BTreeSet<String>,
    ) -> Self {
        let mut apps: Vec<String> = said
            .iter()
            .filter(|name| is_an_app(name, services))
            .take(MAX_APPS)
            .cloned()
            .collect();
        for name in apps_said(Vec::new(), lines.iter().copied(), services) {
            if !apps.contains(&name) && apps.len() < MAX_APPS {
                apps.push(name);
            }
        }
        Self::of_apps(&apps, lines, services, opened)
    }

    fn of_apps(
        apps: &[String],
        lines: &[&str],
        services: &[McpService],
        opened: &BTreeSet<String>,
    ) -> Self {
        let mut all: Vec<AppNeed> = Vec::new();
        for app in apps {
            let mut there: Vec<AppNeed> = connections(app, services)
                .map(|service| AppNeed::of(app, service, opened))
                .collect();
            // One that works is enough, and then the others are not in the way.
            if there.iter().any(AppNeed::is_ready) {
                there.retain(AppNeed::is_ready);
            }
            if there.is_empty() {
                let state = app_named(app).map_or(NeedState::NoKnownAddress, |known| {
                    NeedState::NotConnected(known)
                });
                there.push(AppNeed::missing(app, state));
            }
            for mut need in there {
                need.wants_change = !need.change
                    && matches!(need.state, NeedState::Ready | NeedState::MayDoNothing)
                    && lines.iter().any(|line| changes_something_in(line, app));
                // A connection that two names lead to is there once.
                let is_new = need.service.is_none()
                    || !all.iter().any(|other| other.service == need.service);
                if is_new {
                    all.push(need);
                }
            }
        }
        Self(all)
    }

    /// What a message needs that asks to connect an app, or to use one in a workflow, and
    /// is not there to plan one: a plan has its own card. `about_a_workflow` is whether it
    /// is written to a workflow that is open beside the chat.
    ///
    /// Empty when it only happens to name an app.
    pub fn of_message(
        message: &str,
        about_a_workflow: bool,
        services: &[McpService],
        opened: &BTreeSet<String>,
    ) -> Self {
        let apps = apps_said(Vec::new(), [message], services);
        let needs = Self::of_apps(&apps, &[message], services, opened);
        let text = lower(&words(message));
        let has = |some: &[&str]| text.iter().any(|word| some.contains(&word.as_str()));
        let connects = has(&["connect", "connecting", "connection", "integrate", "mcp"])
            || apps.iter().any(|app| {
                let at = position(&text, app, false).unwrap_or_default();
                text[at.saturating_sub(4)..at]
                    .iter()
                    .any(|word| ["link", "hook", "sign", "log"].contains(&word.as_str()))
            });
        let in_a_workflow = has(&["workflow", "workflows", "automation", "automate"]);
        let something_is_missing = needs.lacks_something();
        let is_shown = connects
            || (in_a_workflow && (something_is_missing || has(&["use", "using"])))
            || (about_a_workflow && something_is_missing);
        if is_shown { needs } else { Self::default() }
    }

    /// What the apps need that `message` names, whatever it asks.
    pub fn named_in(message: &str, services: &[McpService], opened: &BTreeSet<String>) -> Self {
        let apps = apps_said(Vec::new(), [message], services);
        Self::of_apps(&apps, &[message], services, opened)
    }

    pub fn iter(&self) -> impl Iterator<Item = &AppNeed> {
        self.0.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What an open workflow and a message to it are about: the connections of every app the
    /// message names, whatever it asks.
    pub fn services_named(message: &str, services: &[McpService]) -> BTreeSet<String> {
        let apps = apps_said(Vec::new(), [message], services);
        apps.iter()
            .flat_map(|app| connections(app, services))
            .map(|service| service.id.clone())
            .collect()
    }

    /// The connections the apps have, for what they can do.
    pub fn services(&self) -> BTreeSet<String> {
        self.0
            .iter()
            .filter_map(|need| need.service.clone())
            .collect()
    }

    /// Whether there is anything left for the person to do before it can go on.
    pub fn lacks_something(&self) -> bool {
        !self.missing().is_empty() || self.0.iter().any(|need| need.wants_change)
    }

    /// The apps that are not there yet, each once.
    pub fn missing(&self) -> Vec<&AppNeed> {
        let mut missing: Vec<&AppNeed> = Vec::new();
        for need in &self.0 {
            let ready = self
                .0
                .iter()
                .any(|other| other.app == need.app && other.is_ready());
            if !ready && !missing.iter().any(|other| other.app == need.app) {
                missing.push(need);
            }
        }
        missing
    }

    /// Why a plan cannot be built yet, as a sentence. `None` when all of it is there.
    pub fn why_it_waits(&self) -> Option<String> {
        let until: Vec<String> = self
            .missing()
            .into_iter()
            .map(AppNeed::waits_until)
            .collect();
        (!until.is_empty()).then(|| format!("Build it waits until {}.", until.join(", and ")))
    }

    /// What the helper is told of them. It plans with an app that is not there yet: the
    /// person connects it on the card. It writes no step in one.
    pub fn for_the_helper(&self, plans: bool) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut said = vec!["The person's apps this is about, as they are now:".to_owned()];
        for need in &self.0 {
            // Why it failed can be somebody else's words, and they are for the person.
            let is = match &need.state {
                NeedState::Failed(_) => format!("{} could not be connected.", need.name),
                NeedState::NotConnected(_)
                | NeedState::NoKnownAddress
                | NeedState::Connecting
                | NeedState::InTheBrowser
                | NeedState::SignIn
                | NeedState::Paused
                | NeedState::MoreFromThePerson
                | NeedState::NothingThere
                | NeedState::MayDoNothing
                | NeedState::Changed
                | NeedState::Ready => need.words(),
            };
            let mut line = format!("- {is}");
            if need.wants_change && !plans {
                line.push_str(
                    " Workflows may only look things up there. The person can allow changes with \
                     the choice Sovra shows them.",
                );
            }
            said.push(line);
        }
        if !self.missing().is_empty() {
            said.push(
                if plans {
                    "Plan with them as if they were there, by their names. Sovra shows the person \
                     under the plan what is missing and a button for it, so do not ask about it \
                     and do not say how to connect one."
                } else {
                    "Sovra shows the person what is missing under your reply, with a button for \
                     it. Write no step in an app that is not ready, and do nothing in its place. \
                     Say in one short sentence that they can use that button first."
                }
                .to_owned(),
            );
        }
        Some(said.join("\n"))
    }
}

/// Whether `name`, read from a saved chat, is an app or a connection here.
fn is_an_app(name: &str, services: &[McpService]) -> bool {
    app_named(name).is_some()
        || NOT_KNOWN.iter().any(|app| app.name == name)
        || services.iter().any(|service| service.name.trim() == name)
}

/// The connections `app` has: that one, when it is the name of one, and otherwise every
/// one at its official address or under its name.
fn connections<'a>(
    app: &'a str,
    services: &'a [McpService],
) -> impl Iterator<Item = &'a McpService> {
    let is_a_name_of_ours =
        app_named(app).is_some() || NOT_KNOWN.iter().any(|known| known.name == app);
    services.iter().filter(move |service| {
        if !is_a_name_of_ours {
            return service.name.trim() == app;
        }
        app_at(&service.address).is_some_and(|known| known.name == app)
            || position(&words(&service.name), app, false).is_some()
    })
}

/// What the message that asks for a plan again says when an app is to be left out of it.
/// The AI can have written the app's name, and this is sent as the person's message.
pub fn without_it(app: &str) -> String {
    let app = crate::skills::without_shortcuts(app);
    format!("{}do it without {app}.", super::CHANGE_THE_PLAN)
}

#[cfg(test)]
#[path = "needs_tests.rs"]
mod tests;
