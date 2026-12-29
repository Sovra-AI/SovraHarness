//! The page of a project that runs: what Run started, which address answers, and when
//! it stops.
//!
//! Terminals and helpers only say what they printed. One owned task (the keeper) asks
//! each named address whether it answers and is the only one that tells the page, so
//! news is never out of order. Nothing here ever connects anywhere but this computer.

mod files;

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use sovra_core::Event;
use sovra_core::code::live_output::{
    LiveOutput, LivePhase, LiveRun, OutputReader, PageAddress, RunPlan, StartedBy, Stopped,
    addresses_in, failure, run_plan,
};
use sovra_core::code::{CallKind, CodeEntry, CodeEvent, CodeTranscript, ProjectFiles};
use tokio::net::TcpStream;

use super::Events;
pub(super) use files::Served;

/// How often addresses are looked at while something is expected to change.
const TICK: Duration = Duration::from_millis(400);
/// The shortest time between two pictures sent to the page.
const GAP: Duration = Duration::from_millis(80);
/// How long a page may take to answer: a first build can happen while it is asked.
const PATIENCE: Duration = Duration::from_secs(30);
/// How often a page that is shown is checked. Only a connection: a request would fill
/// the project's own log.
const CHECK: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(3)
};
/// Checks in a row without an answer before a page counts as gone.
const MISSES: u8 = 3;
/// How long an address that answers with something other than a page (an API) waits for
/// a page beside it.
const PLAIN: Duration = if cfg!(test) {
    Duration::from_millis(1500)
} else {
    Duration::from_secs(4)
};
/// How long an address nobody pressed Run for is asked before it is forgotten, and how
/// long one that is known to answer rests.
const GIVE_UP: Duration = Duration::from_mins(2);
/// How long a page that went away is still looked for.
const COMES_BACK: Duration = Duration::from_mins(10);
/// A start that has said nothing for this long is called slow.
const SLOW: Duration = Duration::from_mins(1);
/// Most addresses kept at a time. More are not taken, so that a long list printed over
/// and over is not asked over and over.
const MAX_ADDRESSES: usize = 24;

/// Who named an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    /// The command the person pressed Run for.
    Start,
    /// A helper's step, or a terminal of the person's own, printed it.
    Output,
    /// A helper told the person to go there.
    Helper,
}

impl By {
    /// The longest wait between two questions while nothing answers.
    const fn longest_wait(self) -> Duration {
        match self {
            Self::Start => Duration::from_secs(2),
            Self::Output | Self::Helper => Duration::from_secs(5),
        }
    }
}

/// An address somebody named, and what is known of it.
#[derive(Debug)]
struct Named {
    address: PageAddress,
    by: By,
    /// When it is forgotten unless it is named again.
    until: Option<Instant>,
    asking: bool,
    /// Not asked before this.
    next: Instant,
    /// How often it was asked since it was news.
    tries: u32,
    /// It answers, but with something that is not a page.
    plain: Option<Instant>,
    /// It answered with a page when it was last asked.
    page: bool,
}

impl Named {
    /// Whether to ask it now; it counts as asked then.
    fn asks(&mut self, now: Instant) -> bool {
        let asks = !self.asking && self.next <= now;
        self.asking |= asks;
        asks
    }

    /// What is asked. Text that nobody approved names a server, never what is requested
    /// from it: a path can do something.
    fn question(&self) -> PageAddress {
        match self.by {
            By::Start => self.address.clone(),
            By::Output | By::Helper => self.address.first_page(),
        }
    }

    /// Each question without a page waits twice as long as the one before.
    fn answered(&mut self, answer: Answer, now: Instant) {
        self.asking = false;
        self.next = now + (TICK * (1 << self.tries.min(8))).min(self.by.longest_wait());
        self.tries += 1;
        self.page = answer == Answer::Page;
        match answer {
            Answer::Plain => {
                self.plain.get_or_insert(now);
            }
            Answer::Nothing | Answer::Page => self.plain = None,
        }
    }

    /// It answers and another page is in front. Known, so naming it again asks nothing.
    fn rest(&mut self, now: Instant) {
        self.plain = None;
        self.next = now + GIVE_UP;
    }

    /// Something changed that makes it worth asking at once.
    fn ask_again(&mut self, now: Instant) {
        self.tries = 0;
        self.next = now;
    }
}

/// Adds `address`, or renews it. One server is asked at one address.
fn name(list: &mut Vec<Named>, address: PageAddress, by: By, now: Instant) {
    let until = (by != By::Start).then(|| now + GIVE_UP);
    if let Some(known) = list
        .iter_mut()
        .find(|known| known.address.same_server(&address))
    {
        known.until = until;
        let better = match by {
            By::Start => false,
            // A first page opens without a question.
            By::Output => known.by == By::Output && address.path().is_none(),
            By::Helper => true,
        };
        if by == By::Helper && known.by != By::Helper {
            known.by = by;
            known.ask_again(now);
        }
        if better {
            known.address = address;
        }
        return;
    }
    if list.len() == MAX_ADDRESSES {
        // What a helper tells the person counts for more than what was printed.
        let printed = list.iter().position(|named| named.by == By::Output);
        let Some(at) = printed.filter(|_| by == By::Helper) else {
            return;
        };
        list.remove(at);
    }
    list.push(Named {
        address,
        by,
        until,
        asking: false,
        next: now,
        tries: 0,
        plain: None,
        page: false,
    });
}

/// The program Sovra started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Program {
    Going,
    /// Still going, and the person pressed Ctrl+C in its terminal.
    Interrupted,
    /// It ended, or there never was one.
    Ended,
}

/// What is on the page now, with what the page is not told.
#[derive(Debug)]
struct Shown {
    live: LiveRun,
    program: Program,
    /// When the page came or went.
    since: Instant,
    /// When it last printed something.
    heard: Instant,
    named: Vec<Named>,
    /// The page answered with something other than a web page.
    plain: bool,
    checked: Instant,
    checking: bool,
    misses: u8,
    /// Where the page was before it went away.
    gone: Option<PageAddress>,
    served: Option<Served>,
}

impl Shown {
    fn new(live: LiveRun, program: Program, now: Instant) -> Self {
        Self {
            live,
            program,
            since: now,
            heard: now,
            named: Vec::new(),
            plain: false,
            checked: now,
            checking: false,
            misses: 0,
            gone: None,
            served: None,
        }
    }

    fn show(&mut self, address: PageAddress, plain: bool, now: Instant) {
        self.live.phase = LivePhase::Running { address };
        self.plain = plain;
        self.since = now;
        self.checked = now;
        self.misses = 0;
        self.gone = None;
    }

    fn alive(&self) -> bool {
        self.program != Program::Ended
    }

    /// Sovra started it and it is still going, so nothing else takes its place.
    fn holds(&self) -> bool {
        self.alive() && self.live.started_by == StartedBy::Sovra
    }
}

#[derive(Debug, Default)]
struct Session {
    plan: Option<RunPlan>,
    shown: Option<Shown>,
    /// Addresses named by helpers and in the person's own terminals.
    named: Vec<Named>,
    told: LiveOutput,
}

/// One question for an address.
#[derive(Debug)]
struct Ask {
    session: String,
    address: PageAddress,
    /// Only whether something listens there still.
    check: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Page,
    /// Something answers that is not a web page.
    Plain,
    Nothing,
}

#[derive(Debug, Default)]
struct Desk {
    sessions: BTreeMap<String, Session>,
    /// Starts and found pages are numbered over all sessions.
    last: u64,
}

impl Desk {
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// The start `number` of `session`, while it is still the one shown.
    fn shown(&mut self, session: &str, number: u64) -> Option<&mut Shown> {
        self.sessions
            .get_mut(session)?
            .shown
            .as_mut()
            .filter(|shown| shown.live.number == number)
    }

    /// The start that runs, or ran, in terminal `console`.
    fn in_terminal(&mut self, session: &str, console: u32) -> Option<&mut Shown> {
        self.sessions
            .get_mut(session)?
            .shown
            .as_mut()
            .filter(|shown| shown.live.console == Some(console))
    }

    /// Whether anything can change without more news.
    fn waiting(&self) -> bool {
        self.sessions.values().any(|session| {
            !session.named.is_empty()
                || session.shown.as_ref().is_some_and(|shown| {
                    shown.gone.is_some()
                        || matches!(
                            shown.live.phase,
                            LivePhase::Starting { .. } | LivePhase::Running { .. }
                        )
                })
        })
    }

    /// The addresses to ask now, and what time alone changes.
    fn due(&mut self, now: Instant) -> Vec<Ask> {
        let mut asks = Vec::new();
        let mut found = Vec::new();
        for (id, session) in &mut self.sessions {
            session
                .named
                .retain(|named| named.asking || named.until.is_none_or(|until| until > now));
            if session.shown.as_ref().is_none_or(|shown| !shown.holds()) {
                for named in &mut session.named {
                    if named.asks(now) {
                        asks.push(Ask {
                            session: id.clone(),
                            address: named.question(),
                            check: false,
                        });
                    }
                }
                if let Some(at) = waited(&session.named, now) {
                    // An API never takes the place of a page.
                    if session
                        .shown
                        .as_ref()
                        .is_none_or(|shown| shown.live.address().is_none())
                    {
                        found.push((id.clone(), at));
                    } else {
                        session.named[at].rest(now);
                    }
                }
            }
            if let Some(shown) = &mut session.shown {
                shown.due(id, now, &mut asks);
            }
        }
        for (id, at) in found {
            self.found(&id, at, Answer::Plain, now);
        }
        asks
    }

    /// A page nobody pressed Run for is there now.
    fn found(&mut self, id: &str, at: usize, answer: Answer, now: Instant) {
        let number = self.next();
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        let named = session.named.remove(at);
        let mut shown = Shown::new(
            LiveRun {
                number,
                started_by: StartedBy::Someone,
                command: None,
                console: None,
                phase: LivePhase::Stopped {
                    why: Stopped::NoAnswer,
                },
            },
            Program::Ended,
            now,
        );
        shown.show(named.address, answer == Answer::Plain, now);
        session.shown = Some(shown);
    }

    fn answered(&mut self, ask: &Ask, answer: Answer, now: Instant) {
        let Some(session) = self.sessions.get_mut(&ask.session) else {
            return;
        };
        if ask.check {
            if let Some(shown) = &mut session.shown {
                let was_there = shown.live.address().is_some();
                shown.checked(&ask.address, answer != Answer::Nothing, now);
                if was_there && shown.live.address().is_none() {
                    // A page that rested beside it can take its place: perhaps the same
                    // project, started again somewhere else.
                    for named in session.named.iter_mut().filter(|named| named.page) {
                        named.ask_again(now);
                    }
                }
            }
            return;
        }
        if let Some(shown) = &mut session.shown {
            shown.answered(&ask.address, answer, now);
        }
        let Some(at) = session
            .named
            .iter()
            .position(|named| named.asking && named.address.same_server(&ask.address))
        else {
            return;
        };
        let named = &mut session.named[at];
        named.answered(answer, now);
        if answer != Answer::Page {
            return;
        }
        let told = named.by == By::Helper;
        let takes = session.shown.as_ref().is_none_or(|shown| {
            !shown.holds() && (shown.live.address().is_none() || told || shown.plain)
        });
        let in_front = session
            .shown
            .as_ref()
            .and_then(|shown| shown.live.address())
            .is_some_and(|current| current.same_server(&ask.address));
        if in_front {
            // A new number would open the page again for nothing.
            session.named.remove(at);
        } else if takes {
            self.found(&ask.session, at, Answer::Page, now);
        } else {
            session.named[at].rest(now);
        }
    }

    /// What each page must hear, once.
    fn news(&mut self) -> Vec<(String, LiveOutput)> {
        self.sessions
            .iter_mut()
            .filter_map(|(id, session)| {
                // Its own start got the parts and its page answers: from now on Run
                // does without that step, and says so.
                if session.shown.as_ref().is_some_and(|shown| {
                    shown.live.started_by == StartedBy::Sovra && shown.live.address().is_some()
                }) && let Some(plan) = session.plan.as_ref().and_then(RunPlan::installed)
                {
                    session.plan = Some(plan);
                }
                let live = LiveOutput {
                    plan: session.plan.clone(),
                    run: session.shown.as_ref().map(|shown| shown.live.clone()),
                };
                (live != session.told).then(|| {
                    session.told.clone_from(&live);
                    (id.clone(), live)
                })
            })
            .collect()
    }
}

/// The first address that has answered with something other than a page for long enough.
fn waited(named: &[Named], now: Instant) -> Option<usize> {
    named.iter().position(|named| {
        named
            .plain
            .is_some_and(|since| now.duration_since(since) >= PLAIN)
    })
}

impl Shown {
    fn due(&mut self, id: &str, now: Instant, asks: &mut Vec<Ask>) {
        let ask = |address: &PageAddress, check| Ask {
            session: id.to_owned(),
            address: address.clone(),
            check,
        };
        match &mut self.live.phase {
            LivePhase::Starting { slow, .. } => {
                *slow = now.duration_since(self.heard) >= SLOW;
                for named in &mut self.named {
                    if named.asks(now) {
                        asks.push(ask(&named.question(), false));
                    }
                }
                if let Some(at) = waited(&self.named, now) {
                    let address = self.named[at].address.clone();
                    self.show(address, true, now);
                }
            }
            LivePhase::Running { address } => {
                // A page Sovra serves itself is there for as long as it is served.
                if self.served.is_none()
                    && !self.checking
                    && (self.misses > 0 || now.duration_since(self.checked) >= CHECK)
                {
                    self.checking = true;
                    asks.push(ask(address, true));
                }
                // A page beside the plain answer that is shown.
                if self.plain && now.duration_since(self.since) < GIVE_UP {
                    for named in &mut self.named {
                        if !named.address.same_server(address) && named.asks(now) {
                            asks.push(ask(&named.question(), false));
                        }
                    }
                }
            }
            LivePhase::Stopped { .. } => {
                if now.duration_since(self.since) >= COMES_BACK {
                    self.gone = None;
                }
                if let Some(address) = &self.gone
                    && !self.checking
                    && now.duration_since(self.checked) >= CHECK
                {
                    self.checking = true;
                    asks.push(ask(address, true));
                }
            }
            LivePhase::Failed(_) => {}
        }
    }

    /// Whether somebody named a server that is in front already, or that this start
    /// printed itself.
    fn knows(&mut self, address: &PageAddress) -> bool {
        let found = self.live.started_by == StartedBy::Someone;
        if let LivePhase::Running { address: current } = &mut self.live.phase
            && current.same_server(address)
        {
            if found && current.path().is_some() && address.path().is_none() {
                // Its first page opens without a question.
                current.clone_from(address);
            }
            return true;
        }
        self.holds()
            && self
                .named
                .iter()
                .any(|named| named.address.same_server(address))
    }

    /// One of the addresses this start printed was asked.
    fn answered(&mut self, address: &PageAddress, answer: Answer, now: Instant) {
        let Some(named) = self
            .named
            .iter_mut()
            .find(|named| named.asking && named.address.same_server(address))
        else {
            return;
        };
        named.answered(answer, now);
        let waits = matches!(self.live.phase, LivePhase::Starting { .. });
        let address = named.address.clone();
        if answer == Answer::Page && self.alive() && (waits || self.plain) {
            self.show(address, false, now);
        }
    }

    /// The page that is shown, or was, was looked at again.
    fn checked(&mut self, address: &PageAddress, there: bool, now: Instant) {
        self.checking = false;
        self.checked = now;
        match &self.live.phase {
            LivePhase::Running { address: current } if current.same_server(address) => {
                if there {
                    self.misses = 0;
                    return;
                }
                self.misses += 1;
                if self.misses < MISSES {
                    return;
                }
                if self.alive() {
                    // Its program is still going: it is starting its server again,
                    // perhaps at another address.
                    self.heard = now;
                    for named in &mut self.named {
                        named.plain = None;
                        named.ask_again(now);
                    }
                    self.live.phase = LivePhase::Starting {
                        last_line: String::new(),
                        slow: false,
                    };
                } else {
                    self.gone = Some(address.clone());
                    self.since = now;
                    self.live.phase = LivePhase::Stopped {
                        why: Stopped::NoAnswer,
                    };
                }
            }
            LivePhase::Stopped { .. } if there => {
                if let Some(address) = self.gone.take() {
                    self.show(address, self.plain, now);
                }
            }
            LivePhase::Running { .. }
            | LivePhase::Stopped { .. }
            | LivePhase::Starting { .. }
            | LivePhase::Failed(_) => {}
        }
    }
}

/// What the rest of Code tells about pages. Cheap to clone; every call returns at once.
#[derive(Debug, Clone, Default)]
pub(super) struct Pages {
    desk: Arc<Mutex<Desk>>,
    news: Arc<tokio::sync::Notify>,
}

impl Pages {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<R>(&self, change: impl FnOnce(&mut Desk) -> R) -> R {
        let result = change(&mut self.desk());
        self.news.notify_one();
        result
    }

    /// What Run would start in `session`.
    pub(super) fn plan(&self, session: &str, plan: Option<RunPlan>) {
        self.change(|desk| desk.sessions.entry(session.to_owned()).or_default().plan = plan);
    }

    /// Whether Sovra has something going in `session`.
    pub(super) fn busy(&self, session: &str) -> bool {
        self.desk()
            .sessions
            .get(session)
            .and_then(|session| session.shown.as_ref())
            .is_some_and(|shown| shown.live.can_stop())
    }

    /// The person pressed Run: the page says so before anything has started.
    pub(super) fn begin(&self, session: &str, command: Option<&str>) -> u64 {
        self.change(|desk| {
            let number = desk.next();
            let now = Instant::now();
            desk.sessions.entry(session.to_owned()).or_default().shown = Some(Shown::new(
                LiveRun {
                    number,
                    started_by: StartedBy::Sovra,
                    command: command.map(ToOwned::to_owned),
                    console: None,
                    phase: LivePhase::Starting {
                        last_line: String::new(),
                        slow: false,
                    },
                },
                Program::Going,
                now,
            ));
            number
        })
    }

    /// What start `number` runs, now that it was worked out again.
    pub(super) fn runs(&self, session: &str, number: u64, command: Option<&str>) {
        self.change(|desk| {
            if let Some(shown) = desk.shown(session, number) {
                shown.live.command = command.map(ToOwned::to_owned);
            }
        });
    }

    /// Whether start `number` is still the one wanted: Stop can come first.
    pub(super) fn wanted(&self, session: &str, number: u64) -> bool {
        self.desk()
            .shown(session, number)
            .is_some_and(|shown| shown.live.can_stop())
    }

    /// Nothing was started after all.
    pub(super) fn called_off(&self, session: &str, number: u64) {
        self.change(|desk| {
            if let Some(session) = desk.sessions.get_mut(session)
                && session
                    .shown
                    .as_ref()
                    .is_some_and(|shown| shown.live.number == number)
            {
                session.shown = None;
            }
        });
    }

    /// Start `number` runs in terminal `console`.
    pub(super) fn in_console(&self, session: &str, number: u64, console: u32) {
        self.change(|desk| {
            if let Some(shown) = desk.shown(session, number) {
                shown.live.console = Some(console);
            }
        });
    }

    /// Start `number` is a page Sovra serves itself.
    pub(super) fn serving(&self, session: &str, number: u64, served: Served) {
        self.change(|desk| {
            if let Some(shown) = desk.shown(session, number)
                && let Some(address) = PageAddress::served(served.port())
            {
                shown.served = Some(served);
                shown.show(address, false, Instant::now());
            }
        });
    }

    /// Reads what start `number` prints.
    pub(super) fn listen(&self, session: &str, number: u64) -> Listener {
        Listener {
            pages: self.clone(),
            session: session.to_owned(),
            number: Some(number),
            reader: Arc::default(),
        }
    }

    /// Reads what a terminal the person opened prints: a server they start there can be
    /// shown too.
    pub(super) fn overhear(&self, session: &str) -> Listener {
        Listener {
            pages: self.clone(),
            session: session.to_owned(),
            number: None,
            reader: Arc::default(),
        }
    }

    /// Ctrl+C in a terminal is the person ending what runs there, not a mistake.
    pub(super) fn typed(&self, session: &str, console: u32, data: &str) {
        if !data.contains('\u{3}') {
            return;
        }
        if let Some(shown) = self.desk().in_terminal(session, console)
            && shown.alive()
        {
            shown.program = Program::Interrupted;
        }
    }

    /// The person closed a terminal; what Sovra started there ended with it.
    pub(super) fn closed(&self, session: &str, console: u32) {
        self.change(|desk| {
            if let Some(shown) = desk.in_terminal(session, console) {
                shown.live.console = None;
                if shown.alive() {
                    stop(shown);
                }
            }
        });
    }

    /// The person pressed Stop. Answers with the terminal to close.
    pub(super) fn stop(&self, session: &str) -> Option<u32> {
        self.change(|desk| {
            let shown = desk.sessions.get_mut(session)?.shown.as_mut()?;
            if !shown.live.can_stop() {
                return None;
            }
            stop(shown);
            shown.live.console.take()
        })
    }

    /// The terminal the last start of `session` used, when that start has ended: the
    /// next one takes its place instead of piling up terminals.
    pub(super) fn ended_console(&self, session: &str) -> Option<u32> {
        let desk = self.desk();
        let shown = desk.sessions.get(session)?.shown.as_ref()?;
        (!shown.alive()).then_some(shown.live.console).flatten()
    }

    /// The session is archived: nothing of it is served or asked for any more.
    pub(super) fn forget(&self, session: &str) {
        self.desk().sessions.remove(session);
    }

    /// Reads the pages a helper's step or answer names. Called for every event, under
    /// the lock of the conversations, so it only takes notes.
    pub(super) fn overheard(&self, event: &CodeEvent, transcript: Option<&CodeTranscript>) {
        match event {
            CodeEvent::Call { session_id, call }
                if matches!(
                    call.kind,
                    CallKind::Command | CallKind::Service | CallKind::Subagent
                ) && names_something(&call.output) =>
            {
                self.said(session_id, addresses_in(&call.output), By::Output);
            }
            CodeEvent::TurnEnded { session_id, .. } => {
                let answer: Vec<&str> = transcript
                    .into_iter()
                    .flat_map(|transcript| transcript.entries.iter().rev())
                    .take_while(|entry| !matches!(entry, CodeEntry::Prompt(_)))
                    .filter_map(|entry| match entry {
                        CodeEntry::Reply { text, .. } if names_something(text) => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                // The last thing said comes last, so it is the one in front.
                for text in answer.into_iter().rev() {
                    self.said(session_id, addresses_in(text), By::Helper);
                }
            }
            _ => {}
        }
    }

    /// Addresses nobody pressed Run for.
    fn said(&self, session: &str, addresses: Vec<PageAddress>, by: By) {
        if addresses.is_empty() {
            return;
        }
        self.change(|desk| {
            let session = desk.sessions.entry(session.to_owned()).or_default();
            let now = Instant::now();
            for address in addresses {
                let known = session
                    .shown
                    .as_mut()
                    .is_some_and(|shown| shown.knows(&address));
                if !known {
                    name(&mut session.named, address, by, now);
                }
            }
        });
    }
}

/// Cheap, before every line is read.
fn names_something(text: &str) -> bool {
    text.contains("http") || text.contains("localhost") || text.contains("port")
}

fn stop(shown: &mut Shown) {
    shown.program = Program::Ended;
    shown.gone = None;
    shown.named.clear();
    // Dropping it ends the server.
    shown.served = None;
    shown.live.phase = LivePhase::Stopped {
        why: Stopped::ByPerson,
    };
}

/// Reads one terminal's output as it comes.
#[derive(Debug, Clone)]
pub(super) struct Listener {
    pages: Pages,
    session: String,
    /// The start it belongs to; `None` for a terminal the person opened.
    number: Option<u64>,
    reader: Arc<Mutex<OutputReader>>,
}

impl Listener {
    fn reader(&self) -> MutexGuard<'_, OutputReader> {
        self.reader.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn hear(&self, bytes: &[u8]) {
        let (addresses, last) = {
            let mut reader = self.reader();
            (reader.feed(bytes), reader.last_line())
        };
        let Some(number) = self.number else {
            self.pages.said(&self.session, addresses, By::Output);
            return;
        };
        self.pages.change(|desk| {
            let Some(shown) = desk
                .shown(&self.session, number)
                .filter(|shown| shown.alive())
            else {
                return;
            };
            let now = Instant::now();
            shown.heard = now;
            for address in addresses {
                name(&mut shown.named, address, By::Start, now);
            }
            if let (LivePhase::Starting { last_line, slow }, Some(line)) =
                (&mut shown.live.phase, last)
            {
                *last_line = line;
                *slow = false;
            }
        });
    }

    /// The program ended by itself; `worked` is what it said about that.
    pub(super) fn ended(&self, worked: bool) {
        let Some(number) = self.number else {
            return;
        };
        let lines = {
            let mut reader = self.reader();
            let _ = reader.finish();
            reader.last_lines()
        };
        self.pages.change(|desk| {
            let Some(shown) = desk
                .shown(&self.session, number)
                .filter(|shown| shown.alive())
            else {
                return;
            };
            let interrupted = shown.program == Program::Interrupted;
            shown.program = Program::Ended;
            shown.named.clear();
            let opened = shown.live.address().is_some();
            shown.live.phase = if interrupted {
                LivePhase::Stopped {
                    why: Stopped::ByPerson,
                }
            } else if worked {
                LivePhase::Stopped {
                    why: Stopped::Finished,
                }
            } else {
                LivePhase::Failed(failure(shown.live.command.as_deref(), &lines, opened))
            };
        });
    }
}

/// Asks the addresses and tells the page. Ends with the owner.
#[derive(Debug)]
pub(super) struct Keeper {
    pages: Pages,
    task: tokio::task::JoinHandle<()>,
}

impl Keeper {
    pub(super) fn start(pages: Pages, events: Events, handle: &tokio::runtime::Handle) -> Self {
        let task = handle.spawn(keep(pages.clone(), events));
        Self { pages, task }
    }

    pub(super) fn pages(&self) -> &Pages {
        &self.pages
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.task.abort();
        // Ends every page Sovra serves itself.
        self.pages.desk().sessions.clear();
    }
}

async fn keep(pages: Pages, events: Events) {
    let client = match client() {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(%error, "pages of running projects can't be shown");
            return;
        }
    };
    let mut asked = tokio::task::JoinSet::new();
    loop {
        let waiting = pages.desk().waiting();
        tokio::select! {
            () = pages.news.notified() => {}
            Some(done) = asked.join_next(), if !asked.is_empty() => {
                if let Ok((ask, answer)) = done {
                    pages.desk().answered(&ask, answer, Instant::now());
                }
            }
            () = tokio::time::sleep(TICK), if waiting => {}
        }
        let asks = pages.desk().due(Instant::now());
        for ask in asks {
            let client = client.clone();
            asked.spawn(async move {
                let answer = if ask.check {
                    if listens(&ask.address).await {
                        Answer::Plain
                    } else {
                        Answer::Nothing
                    }
                } else {
                    answer(&client, &ask.address).await
                };
                (ask, answer)
            });
        }
        let news = pages.desk().news();
        for (session_id, live) in news {
            if events
                .try_send(Event::Code(CodeEvent::LiveOutput { session_id, live }))
                .is_err()
            {
                return;
            }
        }
        // A busy build prints hundreds of lines a second.
        tokio::time::sleep(GAP).await;
    }
}

const LOOPBACK: [SocketAddr; 2] = [
    SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
    SocketAddr::new(std::net::IpAddr::V6(Ipv6Addr::LOCALHOST), 0),
];

/// A client that can only reach this computer: no proxy, no redirects, and `localhost`
/// is what it says whatever the network's name service answers.
fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs("localhost", &LOOPBACK)
        .timeout(PATIENCE)
        .build()
}

async fn answer(client: &reqwest::Client, address: &PageAddress) -> Answer {
    // A project's own certificate is one nobody has vouched for, so only the browser
    // can say more about it than that something listens.
    if address.secure() {
        return if listens(address).await {
            Answer::Page
        } else {
            Answer::Nothing
        };
    }
    let asked = client
        .get(address.url())
        .header(reqwest::header::ACCEPT, "text/html,*/*;q=0.8")
        .send()
        .await;
    match asked {
        Ok(response) => {
            let html = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|kind| kind.to_str().ok())
                .is_some_and(|kind| {
                    let kind = kind.to_ascii_lowercase();
                    kind.starts_with("text/html") || kind.starts_with("application/xhtml+xml")
                });
            if html || response.status().is_redirection() {
                Answer::Page
            } else {
                Answer::Plain
            }
        }
        Err(_) => Answer::Nothing,
    }
}

/// Whether something listens at `address`.
async fn listens(address: &PageAddress) -> bool {
    let connects = async |ip: std::net::IpAddr| {
        tokio::time::timeout(
            Duration::from_secs(2),
            TcpStream::connect((ip, address.port())),
        )
        .await
        .is_ok_and(|connected| connected.is_ok())
    };
    match address.host() {
        "127.0.0.1" => connects(Ipv4Addr::LOCALHOST.into()).await,
        "[::1]" => connects(Ipv6Addr::LOCALHOST.into()).await,
        _ => {
            connects(Ipv4Addr::LOCALHOST.into()).await || connects(Ipv6Addr::LOCALHOST.into()).await
        }
    }
}

/// What Run starts by itself in `root`. Reads files, so it blocks.
pub(super) fn plan_of(files: &dyn ProjectFiles, root: &str) -> Option<RunPlan> {
    let mut listing = files.list(root, "").ok()?;
    // A very full folder is listed only in part, and installing again would be the
    // wrong guess.
    if listing.truncated
        && let Ok(kind) = std::fs::symlink_metadata(Path::new(root).join("node_modules"))
    {
        listing.items.push(sovra_core::code::FolderEntry {
            path: "node_modules".into(),
            is_folder: kind.is_dir(),
        });
    }
    let package = listing
        .items
        .iter()
        .any(|entry| !entry.is_folder && entry.path == "package.json")
        .then(|| files.read_text(root, "package.json").ok())
        .flatten();
    run_plan(&listing.items, package.as_deref())
}

/// The shell command line that runs `command`.
pub(super) fn shell(command: &str) -> (std::ffi::OsString, Vec<std::ffi::OsString>) {
    if cfg!(windows) {
        (
            "cmd.exe".into(),
            vec!["/D".into(), "/C".into(), command.into()],
        )
    } else {
        ("/bin/sh".into(), vec!["-c".into(), command.into()])
    }
}

#[cfg(test)]
mod tests;
