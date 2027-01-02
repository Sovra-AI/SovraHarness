//! Everyone a person can message, in one place, and what is known of each.
//!
//! A search box and a list. Whoever is chosen opens beside the list where the
//! page has room for both, and in its place where it has not. What is typed
//! for somebody is kept with that person and is never shown with another.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::{
    AnyElement, AppContext as _, Bounds, ElementId, Entity, FontWeight, KeyDownEvent, Role,
    SharedString, Subscription, canvas,
};
use sovra_core::communications::MessageDelivery;
use sovra_core::connections::ConnectionEvent;
use sovra_core::people::{Handle, PeopleBook, PeopleTopic};
use sovra_core::{NavTab, PEOPLE_PAGE, Person, SyncedGroup};

use super::*;
use crate::design::WidthClass;
use crate::projects_view::parts;

const PEOPLE_SAFETY: &str =
    "You read it once more before it goes: nothing is sent until you press Send.";
const PEOPLE_JOIN: &str = "A shared first name does not make two people the same.";
const PEOPLE_TELEGRAM: &str =
    "Telegram only knows chats that have already written to your bot, or a chat you add here.";
const GROUPS_INTRO: &str =
    "The WhatsApp groups you are in. Sovra does not answer group chats automatically.";
const NO_PEOPLE: &str = "Nobody here yet. People come in from your phone once you connect WhatsApp. You can then write to them from here, also before they write to you.";
const NOBODY_SHARED: &str = "WhatsApp is connected, but your phone has not shared anybody yet. That can take a few minutes. Keep your phone online, or ask again.";
const NOT_CONNECTED: &str =
    "WhatsApp is not connected right now, so this was not prepared. What you wrote is still here.";
const NO_WORDS: &str = "Write a message first.";
const NOT_DONE: &str = "Sovra could not do that just now. Nothing was changed. Try again.";

/// Where the People page is, and what was typed on it.
pub(crate) struct PeoplePage {
    found: RefCell<Found>,
    /// What was typed for each person and group, by the id they have.
    typed: HashMap<String, Typed>,
    /// The groups are listed, and not the people.
    groups: bool,
    room: WidthClass,
    /// Where the page was last drawn, to tell how far it is scrolled.
    drawn: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// How far down somebody stands beside the list: where the list was when
    /// they were chosen, so that they are in sight.
    down: Pixels,
    /// Where the list was when somebody took its place.
    list_at: Point<Pixels>,
    /// Holds the keyboard when what it was on goes away.
    focus: FocusHandle,
    open: Opened,
    /// The message that was asked for, until its review is there.
    sending: Option<Sending>,
    /// `WhatsApp` was asked for its people again and has not answered.
    asking: bool,
    /// The message box has the keyboard, so its pill shows the focus edge.
    writing: bool,
}

/// The name the window knows it by.
pub(crate) type PeopleListCache = PeoplePage;

/// What belongs to whoever is open, and starts afresh with the next one.
#[derive(Default)]
struct Opened {
    who: Option<String>,
    /// The folded part is open.
    more: bool,
    /// The number that was chosen, of somebody who has several.
    number: Option<String>,
    /// Cards that are not asked about now.
    later: HashSet<String>,
    /// Somebody else already has what was typed as a way to reach this person.
    taken: Option<Taken>,
    /// Said once the address book shows that it was done.
    waiting: Option<Said>,
    said: Option<Said>,
    problem: Option<(Beside, String)>,
}

struct Taken {
    by: String,
    value: String,
}

/// What a problem of the open person stands beside.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Beside {
    Card,
    Way(Reach),
}

struct Sending {
    /// The person or group it was written for.
    who: String,
    /// The same, as the runtime was told.
    recipient: String,
    text: String,
}

/// What was done, in the words it is said with.
#[derive(Clone)]
enum Said {
    Joined {
        card: String,
        name: String,
    },
    Separated {
        card: String,
        name: String,
    },
    Apart {
        a: String,
        b: String,
        name: String,
    },
    Added {
        person: String,
        reach: Reach,
        value: String,
    },
}

impl Said {
    /// Whether the address book shows that it was done.
    fn is_so(&self, book: &PeopleBook) -> bool {
        let listed = |id: &str| book.people.iter().any(|person| person.id == id);
        match self {
            Self::Joined { card, .. } => !listed(card) && book.card_now(card).is_some(),
            Self::Separated { card, .. } => listed(card),
            Self::Apart { a, b, .. } => book.are_different(a, b),
            Self::Added {
                person,
                reach,
                value,
            } => book
                .who_has(*reach, value)
                .zip(book.card_now(person))
                .is_some_and(|(has, now)| has.id == now.id),
        }
    }

    fn words(&self) -> String {
        match self {
            Self::Joined { name, .. } => {
                format!("{name} is part of this card now, with every way to reach them.")
            }
            Self::Separated { name, .. } => format!("{name} has a card of their own again."),
            Self::Apart { name, .. } => {
                format!("{name} keeps a card of their own. Sovra will not ask about them again.")
            }
            Self::Added { value, .. } => format!("{value} was added."),
        }
    }

    /// What takes it back, and what is said once that is done.
    fn undo(&self) -> Option<(ConnectionCommand, Option<Self>)> {
        match self {
            Self::Joined { card, name } => Some(separate(card, name)),
            Self::Apart { a, b, .. } => Some((tell_apart(a, b, false), None)),
            Self::Separated { .. } | Self::Added { .. } => None,
        }
    }
}

fn separate(card: &str, name: &str) -> (ConnectionCommand, Option<Said>) {
    (
        ConnectionCommand::SeparatePeople {
            card: card.to_owned(),
        },
        Some(Said::Separated {
            card: card.to_owned(),
            name: name.to_owned(),
        }),
    )
}

fn tell_apart(a: &str, b: &str, different: bool) -> ConnectionCommand {
    ConnectionCommand::TellPeopleApart {
        a: a.to_owned(),
        b: b.to_owned(),
        different,
    }
}

/// A box somebody types in, and what listens to it.
struct Field<T> {
    input: Entity<T>,
    _heard: Subscription,
}

/// What was typed for one person or group. A box that was done with is gone,
/// and comes back empty.
#[derive(Default)]
struct Typed {
    message: Option<Field<TextareaState>>,
    email: Option<Field<InputState>>,
    telegram: Option<Field<InputState>>,
    /// Why the message could not be prepared.
    problem: Option<String>,
}

impl Typed {
    fn words(&self, cx: &App) -> String {
        self.message
            .as_ref()
            .map(|field| field.input.read(cx).value().trim().to_owned())
            .unwrap_or_default()
    }

    fn way(&mut self, reach: Reach) -> Option<&mut Option<Field<InputState>>> {
        match reach {
            Reach::Email => Some(&mut self.email),
            Reach::Telegram => Some(&mut self.telegram),
            Reach::Phone | Reach::WhatsApp => None,
        }
    }

    fn whole(&self) -> bool {
        self.message.is_some() && self.email.is_some() && self.telegram.is_some()
    }

    fn fill(&mut self, window: &mut Window, cx: &mut Context<Shell>) {
        if self.message.is_none() {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("Write a message")
                    // One line at rest, so the empty pill is the drawing's 52.
                    .auto_grow(1, 8)
            });
            let heard = cx.subscribe(&input, |shell, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    if let Some(typed) = shell.typed_for_open() {
                        typed.problem = None;
                    }
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::Blur => {
                    shell.people_page.writing = matches!(event, InputEvent::Focus);
                    cx.notify();
                }
                // Enter is a new line here: only the press goes on.
                InputEvent::PressEnter { .. } => {}
            });
            self.message = Some(Field {
                input,
                _heard: heard,
            });
        }
        for (place, reach, example) in [
            (&mut self.email, Reach::Email, "name@example.com"),
            (
                &mut self.telegram,
                Reach::Telegram,
                "Chat number you already know",
            ),
        ] {
            if place.is_some() {
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(example));
            let heard = cx.subscribe(
                &input,
                move |shell, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let open = &mut shell.people_page.open;
                        open.taken = None;
                        if matches!(&open.problem, Some((Beside::Way(at), _)) if *at == reach) {
                            open.problem = None;
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => shell.add_way_to_reach(reach, cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
            *place = Some(Field {
                input,
                _heard: heard,
            });
        }
    }
}

/// Who is open.
#[derive(Clone, Copy)]
enum Open<'a> {
    Person(&'a Person),
    Group(&'a SyncedGroup),
}

impl PeoplePage {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            found: RefCell::default(),
            typed: HashMap::new(),
            groups: false,
            room: WidthClass::Medium,
            drawn: Rc::default(),
            down: Pixels::ZERO,
            list_at: Point::default(),
            focus: cx.focus_handle(),
            open: Opened::default(),
            sending: None,
            asking: false,
            writing: false,
        }
    }

    /// The search has changed: whoever is open stands at the top of a new list.
    pub(crate) fn searched(&mut self) {
        self.down = Pixels::ZERO;
    }

    /// What is known of whoever is open, and nothing while that is still about
    /// the one before: another page chose somebody, and this one has not been
    /// drawn since.
    fn about(&self, selected: Option<&str>) -> Option<&Opened> {
        (self.open.who.as_deref() == selected).then_some(&self.open)
    }

    fn unsent(&self, id: &str, cx: &App) -> bool {
        self.typed
            .get(id)
            .is_some_and(|typed| !typed.words(cx).is_empty())
    }
}

/// What the list last worked out, kept while the address book, the search and
/// the open person stay the same.
#[derive(Default)]
struct Found {
    /// The address book's revision and size, and the search, this was made for.
    key: Option<(u64, usize, String)>,
    /// Places in the address book of everyone the search finds.
    matches: Vec<usize>,
    /// The open person and the places of the cards that may be the same person.
    duplicates: Option<(String, Vec<usize>)>,
    /// How many times the list was searched; tests check a redraw adds none.
    #[cfg(test)]
    searches: usize,
}

impl Found {
    fn sync(&mut self, revision: u64, book: &PeopleBook, query: &str) {
        if self.key.as_ref().is_some_and(|(at, size, asked)| {
            *at == revision && *size == book.people.len() && asked == query
        }) {
            return;
        }
        self.matches = book.search_places(query);
        // The same people may now sit at other places.
        self.duplicates = None;
        self.key = Some((revision, book.people.len(), query.to_owned()));
        #[cfg(test)]
        {
            self.searches += 1;
        }
    }

    /// Places of the cards that may be the same person as `id`. Call after
    /// [`Self::sync`] for the same book.
    fn duplicates(&mut self, book: &PeopleBook, id: &str) -> &[usize] {
        if self.duplicates.as_ref().is_none_or(|(open, _)| open != id) {
            self.duplicates = Some((id.to_owned(), book.possible_duplicate_places(id, 5)));
        }
        self.duplicates
            .as_ref()
            .map_or(&[], |(_, places)| places.as_slice())
    }
}

/// Every `WhatsApp` number of somebody. Without one there is nothing to write to.
fn numbers(person: &Person) -> Vec<&Handle> {
    person
        .handles
        .iter()
        .filter(|handle| handle.reach == Reach::WhatsApp)
        .collect()
}

/// Asks for something to do with people. False when it could not be asked.
fn ask(command: ConnectionCommand, cx: &App) -> bool {
    cx.global::<RuntimeClient>()
        .0
        .send(Command::Connections(command))
        .is_ok()
}

impl Shell {
    /// The message that is being written to whoever is open on People.
    pub fn people_message_draft(&self) -> Option<&Entity<TextareaState>> {
        let typed = self
            .people_page
            .typed
            .get(self.people_selected.as_deref()?)?;
        typed.message.as_ref().map(|field| &field.input)
    }

    fn people_open(&self) -> Option<Open<'_>> {
        let id = self.people_selected.as_deref()?;
        let connections = &self.workspace().connections;
        connections
            .people
            .card_now(id)
            .map(Open::Person)
            .or_else(|| {
                connections
                    .groups
                    .iter()
                    .find(|group| group.id == id)
                    .map(Open::Group)
            })
    }

    fn typed_for_open(&mut self) -> Option<&mut Typed> {
        self.people_page
            .typed
            .get_mut(self.people_selected.as_deref()?)
    }

    /// Somebody was chosen in the list: they open with the keyboard in the
    /// message box. Chosen again beside the list, they close.
    fn choose_on_people(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.people_selected.as_deref() == Some(id) {
            self.close_on_people(window, cx);
            return;
        }
        let top = self.knowledge_scroll.bounds().top();
        let page = &mut self.people_page;
        page.list_at = self.knowledge_scroll.offset();
        page.down = page
            .drawn
            .get()
            .map_or(Pixels::ZERO, |drawn| (top - drawn.top()).max(Pixels::ZERO));
        if !page.room.fits_detail_pane() {
            self.knowledge_scroll.set_offset(Point::default());
        }
        self.people_selected = Some(id.to_owned());
        self.people_arrive(window, cx);
        // Somebody who cannot be messaged from here has no box to write in.
        let writes = match self.people_open() {
            Some(Open::Person(person)) => !numbers(person).is_empty(),
            Some(Open::Group(_)) => true,
            None => false,
        };
        match self.people_message_draft().cloned().filter(|_| writes) {
            Some(message) => message.update(cx, |message, cx| message.focus(window, cx)),
            None => self.people_page.focus.clone().focus(window, cx),
        }
        cx.notify();
    }

    fn close_on_people(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.people_selected = None;
        let page = &mut self.people_page;
        page.open = Opened::default();
        page.down = Pixels::ZERO;
        if !page.room.fits_detail_pane() {
            self.knowledge_scroll.set_offset(page.list_at);
        }
        page.focus.clone().focus(window, cx);
        cx.notify();
    }

    /// Lists the people or the groups. What is open of the other kind closes.
    fn list_on_people(&mut self, groups: bool, window: &mut Window, cx: &mut Context<Self>) {
        let other = match self.people_open() {
            Some(Open::Person(_)) => groups,
            Some(Open::Group(_)) => !groups,
            None => false,
        };
        if other {
            self.close_on_people(window, cx);
        }
        self.people_page.groups = groups;
        cx.notify();
    }

    /// Makes what is open ready to be written in, also for somebody who was
    /// chosen on another page.
    fn people_arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.people_open() {
            Some(Open::Person(_)) => self.people_page.groups = false,
            Some(Open::Group(_)) => self.people_page.groups = true,
            None => {}
        }
        let page = &mut self.people_page;
        if page.open.who != self.people_selected {
            page.open = Opened {
                who: self.people_selected.clone(),
                ..Opened::default()
            };
        }
        if let Some(id) = self.people_selected.clone() {
            page.typed.entry(id).or_default().fill(window, cx);
        }
    }

    /// Whether [`Self::people_arrive`] has something to do.
    fn people_expects(&self) -> bool {
        let page = &self.people_page;
        self.people_selected.as_ref().is_some_and(|id| {
            page.open.who.as_ref() != Some(id)
                || page.typed.get(id).is_none_or(|typed| !typed.whole())
        })
    }

    /// What the runtime says of people and of messages to them. Says whether
    /// the review that was asked for here has come, which waits in the chat.
    pub(crate) fn people_heard(&mut self, event: &ConnectionEvent, cx: &App) -> bool {
        if let ConnectionEvent::PeopleChanged(_) | ConnectionEvent::Loaded(_) = event {
            self.people_revision += 1;
            self.people_page.asking = false;
            self.follow_people(cx);
        } else if let ConnectionEvent::PeopleProblem { about, message } = event {
            self.people_went_wrong(about, message);
        } else if let ConnectionEvent::OutboundChanged(message) = event {
            let here = message.session_id == self.workspace().session_id
                && matches!(
                    message.delivery,
                    MessageDelivery::Review | MessageDelivery::Sending
                );
            let page = &mut self.people_page;
            let came = page
                .sending
                .take_if(|sending| here && sending.text == message.text);
            if let Some(sent) = came {
                // It waits in the chat now. Words typed since then stay.
                if let Some(typed) = page.typed.get_mut(&sent.who)
                    && typed.words(cx) == sent.text
                {
                    typed.message = None;
                }
                return true;
            }
        }
        false
    }

    /// The address book is a new one: what was typed and who is open go along
    /// with a card that was joined onto another, and what was waited for is said.
    fn follow_people(&mut self, cx: &App) {
        let book = &self.workspace().connections.people;
        let gone_onto = |id: &str| {
            book.card_now(id)
                .map(|now| now.id.clone())
                .filter(|now| now != id)
        };
        let open = self.people_selected.as_deref().and_then(gone_onto);
        let typed: Vec<(String, String)> = self
            .people_page
            .typed
            .keys()
            .filter_map(|id| Some((id.clone(), gone_onto(id)?)))
            .collect();
        let waiting = self.people_page.open.waiting.as_ref();
        let is_so = waiting.is_some_and(|said| said.is_so(book));
        let page = &mut self.people_page;
        let done = page.open.waiting.take_if(|_| is_so);
        for (from, to) in typed {
            // Words for the card that went are words for the person. Where both
            // have some, neither is lost: [`other_words`] shows them, and they
            // come back when the cards are separated.
            if page.unsent(&from, cx)
                && !page.unsent(&to, cx)
                && let Some(typed) = page.typed.remove(&from)
            {
                page.typed.insert(to, typed);
            }
        }
        if let Some(now) = open {
            if page.open.who == self.people_selected {
                page.open.who = Some(now.clone());
                page.open.taken = None;
            }
            self.people_selected = Some(now);
        }
        if let Some(said) = done {
            if let Said::Added { reach, .. } = &said
                && let Some(field) = self.typed_for_open().and_then(|typed| typed.way(*reach))
            {
                *field = None;
            }
            let open = &mut self.people_page.open;
            open.problem = None;
            open.said = Some(said);
        }
    }

    fn people_went_wrong(&mut self, about: &PeopleTopic, words: &str) {
        match about {
            PeopleTopic::Message { recipient } => {
                let words = if self.workspace().connections.whatsapp.is_connected() {
                    words
                } else {
                    NOT_CONNECTED
                };
                let page = &mut self.people_page;
                if let Some(sent) = page
                    .sending
                    .take_if(|sending| sending.recipient == *recipient)
                {
                    page.typed.entry(sent.who).or_default().problem = Some(words.to_owned());
                }
            }
            PeopleTopic::Reach { reach, .. } => self.not_done(Beside::Way(*reach), words),
            PeopleTopic::Card { .. } => self.not_done(Beside::Card, words),
        }
    }

    /// What was asked for about whoever is open did not work. Nothing was
    /// asked for when nothing is waited for: then it is about somebody else.
    fn not_done(&mut self, beside: Beside, words: &str) {
        let open = &mut self.people_page.open;
        if open.waiting.take().is_some() {
            open.problem = Some((beside, words.to_owned()));
        }
    }

    /// Asks for a change of the address book. `then` is said once it is done.
    fn change_people(
        &mut self,
        command: ConnectionCommand,
        then: Option<Said>,
        cx: &mut Context<Self>,
    ) {
        let sent = ask(command, cx);
        let open = &mut self.people_page.open;
        open.said = None;
        open.taken = None;
        open.problem = (!sent).then(|| (Beside::Card, NOT_DONE.to_owned()));
        open.waiting = then.filter(|_| sent);
        cx.notify();
    }

    fn add_way_to_reach(&mut self, reach: Reach, cx: &mut Context<Self>) {
        let Some(Open::Person(person)) = self.people_open() else {
            return;
        };
        let person = person.id.clone();
        let value = self
            .typed_for_open()
            .and_then(|typed| typed.way(reach)?.as_ref().map(|field| field.input.clone()))
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        // An address belongs to one person. Who already has it may be this one
        // under another name, and that is asked and never taken for granted.
        let book = &self.workspace().connections.people;
        let taken = book
            .who_has(reach, &value)
            .filter(|by| by.id != person && !book.are_different(&person, &by.id))
            .map(|by| by.id.clone());
        if let Some(by) = taken {
            let open = &mut self.people_page.open;
            open.said = None;
            open.problem = None;
            open.taken = Some(Taken { by, value });
            cx.notify();
            return;
        }
        self.change_people(
            ConnectionCommand::AttachHandle {
                person_id: person.clone(),
                reach,
                value: value.clone(),
            },
            Some(Said::Added {
                person,
                reach,
                value,
            }),
            cx,
        );
    }

    /// Asks for a review of what was written to whoever is open.
    fn write_to_open(&mut self, cx: &mut Context<Self>) {
        let recipient = match self.people_open() {
            Some(Open::Group(group)) => group.id.clone(),
            Some(Open::Person(person)) => match numbers(person).as_slice() {
                [] => return,
                [_] => format!("person:{}", person.id),
                // Which one is never guessed: the one that is chosen on screen.
                several => match self.chosen_number(several) {
                    Some(number) => format!("+{}", number.key),
                    None => return,
                },
            },
            None => return,
        };
        let Some(who) = self.people_selected.clone() else {
            return;
        };
        let text = self
            .typed_for_open()
            .map(|typed| typed.words(cx))
            .unwrap_or_default();
        let problem = if text.is_empty() {
            Some(NO_WORDS)
        } else {
            let sent = ask(
                ConnectionCommand::PrepareMessage {
                    session_id: self.workspace().session_id.clone(),
                    channel: ChannelKind::WhatsApp,
                    recipient: recipient.clone(),
                    text: text.clone(),
                },
                cx,
            );
            self.people_page.sending = sent.then_some(Sending {
                who,
                recipient,
                text,
            });
            (!sent).then_some(NOT_DONE)
        };
        if let Some(typed) = self.typed_for_open() {
            typed.problem = problem.map(str::to_owned);
        }
        cx.notify();
    }

    fn chosen_number<'a>(&self, several: &[&'a Handle]) -> Option<&'a Handle> {
        let chosen = self
            .people_page
            .about(self.people_selected.as_deref())
            .and_then(|open| open.number.as_deref());
        several
            .iter()
            .find(|number| Some(number.key.as_str()) == chosen)
            .or_else(|| several.first())
            .copied()
    }

    /// Puts what was written on a card that is part of this one now under what
    /// is in the message box.
    fn take_other_words(&mut self, card: &str, window: &mut Window, cx: &mut Context<Self>) {
        let words = match self.people_page.typed.get(card) {
            Some(typed) => typed.words(cx),
            None => return,
        };
        let Some(message) = self.people_message_draft().cloned() else {
            return;
        };
        message.update(cx, |message, cx| {
            let before = message.value().trim_end().to_owned();
            let both = if before.is_empty() {
                words
            } else {
                format!("{before}\n\n{words}")
            };
            message.set_value(both, window, cx);
            message.focus(window, cx);
        });
        if let Some(typed) = self.people_page.typed.get_mut(card) {
            typed.message = None;
        }
        cx.notify();
    }

    fn ask_whatsapp_for_people(&mut self, cx: &mut Context<Self>) {
        self.people_page.asking = ask(ConnectionCommand::AskForPeople, cx);
        cx.notify();
    }
}

/// Knowledge → People.
pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let connections = &shell.workspace().connections;
    let page = &shell.people_page;
    let query = shell.people_search_input.read(cx).value().trim().to_owned();
    // The search is worked out when the query or the list changes, not on
    // every redraw of the window: a synced phone book holds thousands.
    page.found
        .borrow_mut()
        .sync(shell.people_revision, &connections.people, &query);
    let beside = page.room.fits_detail_pane();
    let inside =
        if connections.people.people.is_empty() && connections.groups.is_empty() {
            nobody_yet(shell, cx)
        } else {
            match (shell.people_open(), beside) {
                (Some(open), false) => opened(shell, open, false, cx),
                (None, false) => list(shell, &query, cx),
                (open, true) => {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .gap(t.space.large)
                        .child(
                            div()
                                .w(t.layout.detail_width)
                                .flex_shrink_0()
                                .child(list(shell, &query, cx)),
                        )
                        .child(div().flex_1().min_w_0().pt(page.down).child(
                            if let Some(open) = open {
                                opened(shell, open, true, cx)
                            } else {
                                let words = if lists_groups(shell) {
                                    "Choose a group to write to it."
                                } else {
                                    "Choose somebody to write to them."
                                };
                                parts::caption("people-choose", words, cx)
                            },
                        ))
                        .into_any_element()
                }
            }
        };
    let drawn = Rc::clone(&page.drawn);
    v_flex()
        .id("people-list")
        .test_support()
        .role(Role::Group)
        .aria_label("People")
        .relative()
        .w_full()
        .min_w_0()
        .track_focus(&page.focus)
        .tab_stop(false)
        .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" && shell.people_selected.is_some() {
                shell.close_on_people(window, cx);
                cx.stop_propagation();
            }
        }))
        .child(design::width_probe(cx, |shell| &mut shell.people_page.room))
        .child(design::drawn_probe(move |at| drawn.set(Some(at))))
        .when(shell.people_expects(), |page| page.child(arrival(cx)))
        .child(inside)
}

/// Makes the boxes of somebody who was chosen where there was no window to make
/// them with, such as on the home page. Drawn only while they are missing.
fn arrival(cx: &Context<Shell>) -> impl IntoElement + use<> {
    let shell = cx.weak_entity();
    canvas(
        move |_, window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.people_arrive(window, cx);
                cx.notify();
            });
            // A notify during a draw does not ask for another frame.
            window.on_next_frame(move |_, cx| {
                let _ = shell.update(cx, |_, cx| cx.notify());
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_0()
}

/// One person on the home page: their initials and their name.
pub(super) fn face(index: usize, person: &Person, cx: &Context<Shell>) -> Button {
    let t = design::tokens(cx);
    design::button(("knowledge-face", index), "", cx)
        .ghost()
        .h_auto()
        .max_w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.compact)
        .accessibility_label(person.title())
        .child(badge(Some(person.initials()), cx))
        .child(
            div()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Body, cx)
                .child(person.title()),
        )
}

fn plural(count: usize, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 { one } else { many }
}

/// The round badge before a name: initials for a person, a sign for a group.
fn badge(text: Option<String>, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let badge = h_flex()
        .flex_shrink_0()
        .size(t.layout.profile_avatar)
        .rounded(t.radius.pill)
        .items_center()
        .justify_center()
        .bg(t.subtle);
    match text {
        Some(text) => badge
            .child(div().sovra_text(TextRole::Caption, cx).child(text))
            .into_any_element(),
        None => badge
            .child(
                Icon::new(IconName::Users)
                    .small()
                    .text_color(t.text_secondary),
            )
            .into_any_element(),
    }
}

fn open_connections(id: &'static str, cx: &mut Context<Shell>) -> Button {
    design::calm_button(id, "Open Connections", cx)
        .on_click(cx.listener(|shell, _, _, cx| shell.select_tab(NavTab::Connections, cx)))
}

/// Why nobody is here, and what brings them in.
fn nobody_yet(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let connections = &shell.workspace().connections;
    if let Some(failed) = sync_problem(shell, cx) {
        return v_flex()
            .id("people-empty")
            .test_support()
            .role(Role::Group)
            .aria_label("Nobody here yet.")
            .w_full()
            .min_w_0()
            .child(failed)
            .into_any_element();
    }
    let linked = connections.whatsapp.is_linked();
    let words = if linked { NOBODY_SHARED } else { NO_PEOPLE };
    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.medium)
        .child(
            div()
                .id("people-empty")
                .test_support()
                .role(Role::Note)
                .aria_label(words)
                .w_full()
                .min_w_0()
                .max_w(t.layout.reading_width)
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(words)),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .children(linked.then(|| ask_again(shell, "Ask again", cx)))
                .child(design::in_sight(open_connections(
                    "people-open-connections",
                    cx,
                ))),
        )
        .into_any_element()
}

/// The press that asks `WhatsApp` for its people, and that it was asked.
fn ask_again(shell: &Shell, words: &'static str, cx: &mut Context<Shell>) -> AnyElement {
    const ASKING: &str = "Asking WhatsApp for your people…";
    if shell.people_page.asking {
        let t = design::tokens(cx);
        return design::announced(
            div()
                .id("people-asking")
                .test_support()
                .role(Role::Status)
                .aria_label(ASKING),
        )
        .sovra_text(TextRole::Detail, cx)
        .text_color(t.text_secondary)
        .child(ASKING)
        .into_any_element();
    }
    design::in_sight(
        design::calm_button("people-sync-again", words, cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.ask_whatsapp_for_people(cx))),
    )
    .into_any_element()
}

/// `WhatsApp` could not be asked for its people. Who is here stays.
fn sync_problem(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let connections = &shell.workspace().connections;
    let words = connections
        .people
        .pull_failed()
        .then(|| connections.people.note.clone())
        .flatten()?;
    let actions = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .child(ask_again(shell, "Try again", cx))
        .child(design::in_sight(open_connections(
            "people-open-connections",
            cx,
        )));
    Some(parts::problem(
        "people-sync-problem",
        words,
        Some(actions.into_any_element()),
        cx,
    ))
}

/// Whether the groups are listed and not the people.
fn lists_groups(shell: &Shell) -> bool {
    let connections = &shell.workspace().connections;
    if connections.people.people.is_empty() || connections.groups.is_empty() {
        return connections.people.people.is_empty();
    }
    match shell.people_open() {
        Some(Open::Person(_)) => false,
        Some(Open::Group(_)) => true,
        None => shell.people_page.groups,
    }
}

/// The search box and, under it, the people or the groups it finds.
fn list(shell: &Shell, query: &str, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let connections = &shell.workspace().connections;
    let people = &connections.people.people;
    // One prepared term for every group: a phone can be in hundreds of them.
    let wanted = sovra_core::text_search::Needle::new(query);
    let groups: Vec<&SyncedGroup> = connections
        .groups
        .iter()
        .filter(|group| wanted.found_in(&group.subject))
        .collect();
    let found = shell.people_page.found.borrow().matches.len();
    let both = !people.is_empty() && !connections.groups.is_empty();
    let of_groups = lists_groups(shell);
    let choice = both.then(|| {
        let tab =
            |id: &'static str, name: &str, count: usize, groups: bool, cx: &Context<Shell>| {
                design::in_sight(
                    design::library::tab(id, format!("{name} {count}"), of_groups == groups, cx)
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.list_on_people(groups, window, cx);
                        })),
                )
            };
        h_flex()
            .id("people-or-groups")
            .test_support()
            .role(Role::Group)
            .aria_label("What is listed")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .child(tab("people-show-people", "People", found, false, cx))
            .child(tab("people-show-groups", "Groups", groups.len(), true, cx))
    });
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            Input::new(&shell.people_search_input)
                .id("people-search")
                .prefix(Icon::new(IconName::Search).small())
                .cleanable(true)
                .aria_label("Find someone by name, number or app"),
        )
        .children(sync_problem(shell, cx))
        .children(choice)
        .child(if of_groups {
            groups_found(shell, &groups, query, cx)
        } else {
            people_found(shell, query, cx)
        })
        .into_any_element()
}

/// How many there are, or that nobody matches and the way out of that.
fn count_line(
    id: &'static str,
    words: String,
    none: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .px(t.space.small)
        .child(
            div()
                .id(id)
                .test_support()
                .role(Role::Status)
                .aria_label(words.clone())
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(design::paragraph(words)),
        )
        .children(none.then(|| {
            design::in_sight(
                design::text_button("people-clear-search", "Clear", cx)
                    .accessibility_label("Clear the search")
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.people_search_input.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                        cx.notify();
                    })),
            )
        }))
}

fn people_found(shell: &Shell, query: &str, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let book = &shell.workspace().connections.people;
    let (found, shown) = {
        let list = shell.people_page.found.borrow();
        let shown: Vec<&Person> = list
            .matches
            .iter()
            .take(shell.people_shown)
            .filter_map(|place| book.people.get(*place))
            .collect();
        (list.matches.len(), shown)
    };
    let total = book.people.len();
    let count = match (query.is_empty(), found) {
        (true, _) => format!("{total} {}", plural(total, "person", "people")),
        (false, 0) => {
            format!("No one matches “{query}”. Try part of a name, or a few digits of a number.")
        }
        (false, found) => format!("{found} of {total} match “{query}”"),
    };
    let more = found - shown.len();
    let mut rows = v_flex()
        .id("people-rows")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.hair);
    for (index, person) in shown.iter().enumerate() {
        rows = rows.child(row(
            shell,
            &person.id,
            ("person-card", index).into(),
            ("person-channels", index).into(),
            ("person-unsent", index).into(),
            (
                Some(person.initials()),
                person.title(),
                reach_summary(person),
            ),
            cx,
        ));
    }
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(count_line("people-count", count, found == 0, cx))
        .when(found > 0, |list| list.child(rows))
        .children((more > 0).then(|| {
            design::in_sight(
                design::calm_button(
                    "people-show-more",
                    format!("Show {} more", more.min(PEOPLE_PAGE)),
                    cx,
                )
                .self_start()
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.people_shown += PEOPLE_PAGE;
                    cx.notify();
                })),
            )
        }))
        .into_any_element()
}

fn groups_found(
    shell: &Shell,
    groups: &[&SyncedGroup],
    query: &str,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let total = shell.workspace().connections.groups.len();
    let found = groups.len();
    let count = match (query.is_empty(), found) {
        (true, _) => format!("{total} {}", plural(total, "group", "groups")),
        (false, 0) => format!("No group matches “{query}”. Try part of its name."),
        (false, found) => format!("{found} of {total} match “{query}”"),
    };
    let more = found.saturating_sub(shell.people_groups_shown);
    let mut rows = v_flex()
        .id("whatsapp-group-rows")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.hair);
    for (index, group) in groups.iter().take(shell.people_groups_shown).enumerate() {
        rows = rows.child(row(
            shell,
            &group.id,
            ("whatsapp-group-card", index).into(),
            ("whatsapp-group-kind", index).into(),
            ("whatsapp-group-unsent", index).into(),
            (None, group.title().to_owned(), "WhatsApp group".to_owned()),
            cx,
        ));
    }
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(div().px(t.space.small).child(parts::caption(
            "whatsapp-groups-intro",
            GROUPS_INTRO,
            cx,
        )))
        .child(count_line("whatsapp-groups-count", count, found == 0, cx))
        .when(found > 0, |list| list.child(rows))
        .children((more > 0).then(|| {
            design::in_sight(
                design::calm_button(
                    "whatsapp-groups-show-more",
                    format!("Show {} more groups", more.min(PEOPLE_PAGE)),
                    cx,
                )
                .self_start()
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.people_groups_shown += PEOPLE_PAGE;
                    cx.notify();
                })),
            )
        }))
        .into_any_element()
}

/// One line of the list: who it is, how to reach them, and whether something
/// that was written to them has not been sent.
fn row(
    shell: &Shell,
    who: &str,
    card: ElementId,
    reach_id: ElementId,
    unsent_id: ElementId,
    (sign, name, reach): (Option<String>, String, String),
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let unsent = shell.people_page.unsent(who, cx);
    let open = shell.people_selected.as_deref() == Some(who);
    let spoken = if unsent {
        format!("{name}. Not sent yet. {reach}")
    } else {
        format!("{name}. {reach}")
    };
    let who = who.to_owned();
    design::in_sight(
        design::button(card, "", cx)
            .ghost()
            .w_full()
            .h_auto()
            .justify_start()
            .gap(t.space.small)
            .px(t.space.small)
            .py(t.space.snug)
            .toggled(open)
            .when(open, |row| row.bg(t.nav_active_background))
            .accessibility_label(spoken)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.choose_on_people(&who, window, cx);
            }))
            .child(badge(sign, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_left()
                            .sovra_text(TextRole::Body, cx)
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .children(unsent.then(|| {
                        div()
                            .id(unsent_id)
                            .test_support()
                            .role(Role::Note)
                            .aria_label("Not sent yet")
                            .w_full()
                            .truncate()
                            .text_left()
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(cx.theme().warning)
                            .child("Not sent yet")
                    }))
                    .child(
                        div()
                            .id(reach_id)
                            .test_support()
                            .role(Role::Note)
                            .aria_label(reach.clone())
                            .w_full()
                            .truncate()
                            .text_left()
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(t.text_secondary)
                            .child(reach),
                    ),
            ),
    )
}

/// Whoever is open: beside the list, or in its place with a way back to it.
fn opened(shell: &Shell, open: Open<'_>, beside: bool, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let (id, name, sign, reach): (ElementId, String, Option<String>, String) = match open {
        Open::Person(person) => (
            ("person-open", place_of(shell, open)).into(),
            person.title(),
            Some(person.initials()),
            reach_summary(person),
        ),
        Open::Group(group) => (
            ("whatsapp-group-open", place_of(shell, open)).into(),
            group.title().to_owned(),
            None,
            "WhatsApp group".to_owned(),
        ),
    };
    let back = (!beside).then(|| {
        let words = match open {
            Open::Person(_) => "Back to people",
            Open::Group(_) => "Back to groups",
        };
        design::in_sight(
            design::quiet_button("people-back", Some(IconName::ArrowLeft), words, None, cx)
                .self_start()
                .on_click(cx.listener(|shell, _, window, cx| shell.close_on_people(window, cx))),
        )
    });
    let close = beside.then(|| {
        design::in_sight(
            design::quiet_icon_button("people-close", IconName::X, format!("Close {name}"), cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.close_on_people(window, cx))),
        )
    });
    let head = h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(badge(sign, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .id("people-open-name")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(name.clone())
                        .w_full()
                        .whitespace_normal()
                        .sovra_text(TextRole::Title, cx)
                        .child(name.clone()),
                )
                .child(parts::caption("people-open-reach", reach, cx)),
        )
        .children(close);
    let body = match open {
        Open::Person(person) => person_body(shell, person, cx),
        Open::Group(group) => group_body(shell, group, cx),
    };
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(name)
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .when(beside, |card| {
            card.sovra_surface(Surface::Matte, cx).p(t.space.large)
        })
        .children(back)
        .child(head)
        .children(body)
        .into_any_element()
}

/// The place of whoever is open among those that are listed, as their row has it.
fn place_of(shell: &Shell, open: Open<'_>) -> usize {
    let connections = &shell.workspace().connections;
    match open {
        Open::Person(person) => shell
            .people_page
            .found
            .borrow()
            .matches
            .iter()
            .position(|place| {
                let listed = connections.people.people.get(*place);
                listed.is_some_and(|listed| listed.id == person.id)
            }),
        Open::Group(group) => connections
            .groups
            .iter()
            .position(|listed| listed.id == group.id),
    }
    .unwrap_or_default()
}

fn person_body(shell: &Shell, person: &Person, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let about = shell.people_page.about(shell.people_selected.as_deref());
    let mut body = Vec::new();
    let numbers = numbers(person);
    if numbers.is_empty() {
        body.push(cannot_message(shell, person, cx));
    } else {
        if numbers.len() > 1 {
            body.push(which_number(shell, &numbers, cx));
        }
        // With several numbers the chip says which one the message goes to.
        let to = match shell.chosen_number(&numbers) {
            Some(number) if numbers.len() > 1 => {
                format!("{} · {}", person.title(), number.label)
            }
            Some(_) | None => person.title(),
        };
        let press = Press {
            id: ("person-prepare", place_of(shell, Open::Person(person))).into(),
            name: "Message on WhatsApp",
        };
        body.push(writing(shell, &person.title(), to, press, cx));
        body.extend(other_words(shell, person, cx));
    }
    if let Some(said) = about.and_then(|open| open.said.as_ref()) {
        body.push(what_was_done(said, cx));
    }
    if let Some((Beside::Card, words)) = about.and_then(|open| open.problem.as_ref()) {
        body.push(parts::problem(
            "people-card-problem",
            words.clone(),
            None,
            cx,
        ));
    }
    body.extend(same_person(shell, person, cx));
    body.extend(other_cards(shell, person, cx));
    body.push(ways_to_reach(shell, person, cx));
    body
}

fn group_body(shell: &Shell, group: &SyncedGroup, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let t = design::tokens(cx);
    let place = place_of(shell, Open::Group(group));
    let press = Press {
        id: ("whatsapp-group-prepare", place).into(),
        name: "Message this group",
    };
    let open = is_more_open(shell);
    let details = v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.compact)
        .child(more("whatsapp-group-details", "Details".into(), open, cx))
        .children(open.then(|| {
            let words = format!("The address WhatsApp has for this group: {}", group.id);
            div()
                .id(("whatsapp-group-id", place))
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(design::paragraph(words))
        }));
    vec![
        writing(shell, group.title(), group.title().to_owned(), press, cx),
        details.into_any_element(),
    ]
}

fn is_more_open(shell: &Shell) -> bool {
    shell
        .people_page
        .about(shell.people_selected.as_deref())
        .is_some_and(|open| open.more)
}

/// The line that opens what is wanted seldom, and folds it away again.
fn more(
    id: &'static str,
    words: String,
    open: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let sign = if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    design::in_sight(
        design::quiet_button(id, Some(sign), words, None, cx)
            .self_start()
            .toggled(open)
            .on_click(cx.listener(|shell, _, _, cx| {
                let open = &mut shell.people_page.open;
                open.more = !open.more;
                cx.notify();
            })),
    )
}

/// The round arrow of the message box: its id and what it is called. A press
/// prepares a review in the chat and sends nothing, so it keeps its name.
struct Press {
    id: ElementId,
    name: &'static str,
}

/// What the arrow says under the mouse: the message is looked at before it goes.
const REVIEWED_FIRST: &str = "Review this message before it is sent";

/// The message box, what happens after it, and the press that goes on. `name`
/// is who reads it, and `to` what the chip calls them.
fn writing(
    shell: &Shell,
    name: &str,
    to: String,
    press: Press,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let typed = shell
        .people_selected
        .as_ref()
        .and_then(|id| shell.people_page.typed.get(id));
    let message = typed.and_then(|typed| typed.message.as_ref());
    let problem = typed.and_then(|typed| typed.problem.clone());
    let ready = typed.is_some_and(|typed| !typed.words(cx).is_empty());
    // In a low window with large text the name alone fills the page.
    let in_sight = message.and(shell.people_selected.as_ref()).map(|id| {
        design::library::comes_into_sight(
            SharedString::from(format!("people-writing-{id}")),
            [&shell.knowledge_scroll],
        )
    });
    // Who the message is for, or why it cannot go anywhere yet.
    let chip = if problem.as_deref() == Some(NOT_CONNECTED) {
        design::message_chip(
            "people-message-to",
            design::ChipKind::Problem,
            None,
            "WhatsApp is not connected",
            cx,
        )
    } else {
        design::message_chip(
            "people-message-to",
            design::ChipKind::To,
            Some("To"),
            to,
            cx,
        )
    };
    // A narrow pane has no room for a name beside the words: there the chip
    // stands above the box, and the words keep the whole line.
    let chip_above = shell.people_page.room == WidthClass::Compact;
    // The arrow can be pressed while the box is empty, so that the page can
    // say "Write a message first." to somebody who cannot see that it is idle.
    let arrow = design::send_button_pressable(press.id, ready, cx)
        .accessibility_label(press.name)
        .tooltip(REVIEWED_FIRST)
        .on_click(cx.listener(|shell, _, _, cx| shell.write_to_open(cx)));
    let mut pill =
        design::message_pill_growing("people-message-box", shell.people_page.writing, cx);
    let mut above = None;
    if chip_above {
        above = Some(h_flex().w_full().min_w_0().child(chip));
    } else {
        // The name gives way at half the box, so the words keep room.
        pill = pill.child(design::pill_chip_slot(chip, cx).max_w(gpui_kit::relative(0.5)));
    }
    let pill = pill
        .children(message.map(|field| {
            design::pill_field(
                Textarea::new(&field.input)
                    .aria_label(format!("Write a message to {name}"))
                    .appearance(false)
                    .bordered(false)
                    .w_full(),
                cx,
            )
            .id("people-message")
            .test_support()
        }))
        // Without a box to write in, the arrow still stands at the far end.
        .children(message.is_none().then(|| div().flex_1().min_w_0()))
        .child(design::pill_slot(design::in_sight(arrow), cx));
    let writes = v_flex()
        .relative()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .children(above)
        .child(pill)
        .children(in_sight);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(writes)
        .children(problem.map(|words| {
            let connect = (words == NOT_CONNECTED).then(|| {
                design::in_sight(open_connections("people-problem-connections", cx))
                    .into_any_element()
            });
            parts::problem("people-message-problem", words, connect, cx)
        }))
        .child(parts::caption("people-safety", PEOPLE_SAFETY, cx))
        .into_any_element()
}

/// What was written on another card before it became part of this one, when the
/// message box had words of its own. Nothing typed may be out of sight.
fn other_words(shell: &Shell, person: &Person, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let t = design::tokens(cx);
    let book = &shell.workspace().connections.people;
    let kept = book
        .ids_of(&person.id)
        .into_iter()
        .flat_map(|id| book.joined_onto(id))
        .filter_map(|card| {
            let words = shell.people_page.typed.get(&card.id)?.words(cx);
            (!words.is_empty()).then(|| (card.id.clone(), card.title(), words))
        })
        .collect::<Vec<_>>();
    kept.into_iter()
        .enumerate()
        .map(|(index, (card, name, words))| {
            let said = SharedString::from(format!(
                "You also wrote this on the card of {name}, which is part of this one now: “{words}”"
            ));
            let why = format!("You wrote this on the card of {name}, which is part of this one now");
            // The drawing's waiting message: the words whole in a dashed
            // bubble, under a line that says where they were written.
            let kept = design::own_bubble(
                ("people-other-words-kept", index),
                design::paragraph(words),
            )
            .waiting(true)
            .caption(
                design::caption_line(cx)
                    .whitespace_normal()
                    .child(div().min_w_0().child(why)),
            );
            v_flex()
                .w_full()
                .min_w_0()
                .items_end()
                .gap(t.space.compact)
                .child(
                    design::announced(
                        div()
                            .id(("people-other-words", index))
                            .test_support()
                            .role(Role::Status)
                            .aria_label(said),
                    )
                    .w_full()
                    .min_w_0()
                    .child(kept),
                )
                .child(design::in_sight(
                    design::calm_button(
                        ("people-take-words", index),
                        "Add it to the message",
                        cx,
                    )
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.take_other_words(&card, window, cx);
                    })),
                ))
                .into_any_element()
        })
        .collect()
}

/// Somebody with several numbers: the one the message goes to is in sight.
fn which_number(shell: &Shell, numbers: &[&Handle], cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let chosen = shell
        .chosen_number(numbers)
        .map(|number| number.key.clone());
    h_flex()
        .id("people-numbers")
        .test_support()
        .role(Role::Group)
        .aria_label("The number the message goes to")
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.compact)
        .child(
            div()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child("Send to"),
        )
        .children(numbers.iter().enumerate().map(|(index, number)| {
            let key = number.key.clone();
            design::in_sight(
                design::library::tab(
                    ("people-number", index),
                    number.label.clone(),
                    chosen.as_ref() == Some(&number.key),
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.people_page.open.number = Some(key.clone());
                    cx.notify();
                })),
            )
        }))
        .into_any_element()
}

/// Why there is no message box, and what helps.
fn cannot_message(shell: &Shell, person: &Person, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let name = person.title();
    let words = if shell.workspace().connections.whatsapp.is_linked() {
        format!(
            "You can write to people on WhatsApp from here, and no WhatsApp number is saved for {name}. Save the number in the contacts on your phone, and it comes in by itself."
        )
    } else {
        "You can write to people on WhatsApp from here, and WhatsApp is not connected. Connect it, and the numbers on your phone come in.".to_owned()
    };
    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(parts::caption("people-cannot-message", words, cx))
        .child(design::in_sight(open_connections(
            "people-open-connections",
            cx,
        )))
        .into_any_element()
}

/// What was just done, with the press that takes it back.
fn what_was_done(said: &Said, cx: &mut Context<Shell>) -> AnyElement {
    let words = said.words();
    let undo = said.undo().map(|(command, then)| {
        design::in_sight(
            design::text_button("people-undo", "Undo", cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    shell.change_people(command.clone(), then.clone(), cx);
                },
            )),
        )
    });
    // The drawing's event row: a small green tick, then what was done.
    let row = design::announced(
        design::event_row(
            "people-said",
            design::RoundMark::Done,
            design::paragraph(words.clone()),
            cx,
        )
        .role(Role::Status)
        .aria_label(words),
    );
    // The card has no column of marks, so the row starts at its edge.
    let row = if design::is_rtl(cx) {
        row.pr_0()
    } else {
        row.pl_0()
    };
    row.flex_wrap().children(undo).into_any_element()
}

/// Asks whether another card is the same person, one card at a time. The
/// person decides: nothing is joined by itself.
fn same_person(shell: &Shell, person: &Person, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let book = &shell.workspace().connections.people;
    let about = shell.people_page.about(shell.people_selected.as_deref())?;
    let listed = |id: &str| book.people.iter().find(|person| person.id == id);
    let taken = about.taken.as_ref();
    let other = match taken {
        Some(taken) => listed(&taken.by)?,
        // Worked out once for the open person, not on every redraw.
        None => shell
            .people_page
            .found
            .borrow_mut()
            .duplicates(book, &person.id)
            .iter()
            .filter_map(|place| book.people.get(*place))
            .find(|other| !about.later.contains(&other.id))?,
    };
    let (stays, goes) = book.would_join(&person.id, &other.id)?;
    let (name, them) = (person.title(), other.title());
    let question = match taken {
        Some(taken) => format!(
            "{} is already saved with {them}. Is that the same person as {name}?",
            taken.value
        ),
        None => format!("Is {them} the same person as {name}?"),
    };
    let after = format!(
        "If they are, both become one card with the name {}, with every way to reach them. You can separate them again.",
        stays.title()
    );
    let joined = Said::Joined {
        card: goes.id.clone(),
        name: goes.title(),
    };
    let (keep, merge) = (person.id.clone(), other.id.clone());
    let apart = Said::Apart {
        a: keep.clone(),
        b: merge.clone(),
        name: them.clone(),
    };
    let (a, b, later) = (keep.clone(), merge.clone(), merge.clone());
    let buttons = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .child(design::in_sight(
            design::calm_button(("person-link", 0usize), "Same person", cx)
                .accessibility_label(format!("Same person as {them}"))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.change_people(
                        ConnectionCommand::LinkPeople {
                            keep: keep.clone(),
                            merge: merge.clone(),
                        },
                        Some(joined.clone()),
                        cx,
                    );
                })),
        ))
        .child(design::in_sight(
            design::calm_button(("person-different", 0usize), "Different people", cx)
                .accessibility_label(format!("{them} and {name} are different people"))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.change_people(tell_apart(&a, &b, true), Some(apart.clone()), cx);
                })),
        ))
        .child(design::in_sight(
            design::text_button(("person-not-now", 0usize), "Not now", cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    let open = &mut shell.people_page.open;
                    if open.taken.take().is_none() {
                        open.later.insert(later.clone());
                    }
                    cx.notify();
                },
            )),
        ));
    Some(
        v_flex()
            .id("people-join")
            .test_support()
            .role(Role::Group)
            .aria_label(question.clone())
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Item, cx)
                    .child(design::paragraph(question)),
            )
            .child(parts::caption(
                "people-join-who",
                format!("{them}: {}", reach_summary(other)),
                cx,
            ))
            .child(buttons)
            .child(parts::caption("people-join-after", after, cx))
            .child(parts::caption("people-join-hint", PEOPLE_JOIN, cx))
            .into_any_element(),
    )
}

/// The cards that were joined onto this one, and those that were said to be
/// somebody else, each with the press that takes it back.
fn other_cards(shell: &Shell, person: &Person, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let t = design::tokens(cx);
    let book = &shell.workspace().connections.people;
    let line = |words: String, press: Button, cx: &Context<Shell>| {
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Detail, cx)
                    .text_color(t.text_secondary)
                    .child(words),
            )
            .child(design::in_sight(press))
            .into_any_element()
    };
    let mut lines = Vec::new();
    for (index, card) in book.joined_onto(&person.id).enumerate() {
        let name = card.title();
        let (command, then) = separate(&card.id, &name);
        let press = design::text_button(("person-separate", index), "Separate again", cx)
            .accessibility_label(format!("Separate {name} again"))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.change_people(command.clone(), then.clone(), cx);
            }));
        lines.push(line(format!("Joined with {name}."), press, cx));
    }
    let different = book
        .said_different(&person.id)
        .into_iter()
        .filter_map(|id| book.card_now(id));
    for (index, other) in different.enumerate() {
        let name = other.title();
        let command = tell_apart(&person.id, &other.id, false);
        let press = design::text_button(("person-ask-again", index), "Ask again", cx)
            .accessibility_label(format!("Ask again about {name}"))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.change_people(command.clone(), None, cx);
            }));
        lines.push(line(
            format!("You said {name} is somebody else."),
            press,
            cx,
        ));
    }
    lines
}

/// An email address or a Telegram chat, added to the card by hand.
fn ways_to_reach(shell: &Shell, person: &Person, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let open = is_more_open(shell);
    let fold = v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(more(
            "people-reach-toggle",
            format!("Other ways to reach {}", person.title()),
            open,
            cx,
        ));
    let typed = shell
        .people_selected
        .as_ref()
        .and_then(|id| shell.people_page.typed.get(id));
    let Some(typed) = typed.filter(|_| open) else {
        return fold.into_any_element();
    };
    let problem = shell
        .people_page
        .about(shell.people_selected.as_deref())
        .and_then(|open| open.problem.as_ref());
    let way = |field: Option<&Field<InputState>>,
               reach: Reach,
               (id, label): (&'static str, &'static str),
               (press, words): (&'static str, &'static str),
               wrong: &'static str,
               cx: &mut Context<Shell>| {
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .children(field.map(|field| {
                        div()
                            .flex_1()
                            .min_w(t.board.name_least)
                            .child(Input::new(&field.input).id(id).aria_label(label))
                    }))
                    .child(design::in_sight(
                        design::calm_button(press, words, cx).on_click(
                            cx.listener(move |shell, _, _, cx| shell.add_way_to_reach(reach, cx)),
                        ),
                    )),
            )
            .children(
                problem
                    .filter(|(beside, _)| *beside == Beside::Way(reach))
                    .map(|(_, words)| parts::problem(wrong, words.clone(), None, cx)),
            )
    };
    let email = way(
        typed.email.as_ref(),
        Reach::Email,
        ("people-email", "Email address"),
        ("people-add-email", "Add email"),
        "people-email-problem",
        cx,
    );
    let telegram = way(
        typed.telegram.as_ref(),
        Reach::Telegram,
        ("people-telegram", "Telegram chat you already know"),
        ("people-add-telegram", "Add Telegram chat"),
        "people-telegram-problem",
        cx,
    );
    let prompt = format!("Add a way to reach {}.", person.title());
    fold.child(
        v_flex()
            .id("people-reach")
            .test_support()
            .role(Role::Group)
            .aria_label(prompt.clone())
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(parts::caption("people-reach-prompt", prompt, cx))
            .child(email)
            .child(telegram)
            .child(parts::caption("people-telegram-note", PEOPLE_TELEGRAM, cx)),
    )
    .into_any_element()
}

/// `WhatsApp +447700900111 · Email sam@school.example`, most direct first.
fn reach_summary(person: &Person) -> String {
    let parts: Vec<String> = [Reach::Phone, Reach::WhatsApp, Reach::Telegram, Reach::Email]
        .into_iter()
        .flat_map(|reach| {
            person
                .handles
                .iter()
                .filter(move |handle| handle.reach == reach)
                .map(move |handle| format!("{} {}", reach.label(), handle.label))
        })
        .collect();
    if parts.is_empty() {
        "No phone, WhatsApp, Telegram, or email saved yet".to_owned()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::Found;
    use sovra_core::people::{PeopleBook, Reach};

    /// A synced phone book holds thousands, and the window is drawn often.
    #[test]
    fn a_redraw_does_not_search_the_list_again() {
        let mut book = PeopleBook::default();
        for index in 0..3_000 {
            let number = format!("+4477{index:08}");
            assert!(book.observe_handle(Reach::WhatsApp, &number, &format!("Person {index}")));
        }
        let mut found = Found::default();
        for _ in 0..5 {
            found.sync(1, &book, "person 29");
        }
        assert_eq!(found.searches, 1);
        assert_ne!(found.matches, [] as [usize; 0]);
        found.sync(1, &book, "");
        assert_eq!((found.searches, found.matches.len()), (2, 3_000));
        // The same query after the address book changed.
        found.sync(2, &book, "");
        assert_eq!(found.searches, 3);
    }
}
