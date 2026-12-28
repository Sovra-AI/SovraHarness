//! What a step can do, to choose from: one short list with a field over it.
//!
//! It opens at the **+** that was pressed, and in an open card to change what
//! its step does. First come the kinds of step in plain words, then the apps a
//! person connected; an app opens to what it can do, in the same place. Typing
//! looks through all of it at once, and its last line hands the words to
//! Sovra's helper.
//!
//! What a step may not use in an app is shown as well, closed, with the reason
//! and the way to allow it. Whether something may be used is
//! `McpService::standing_in_workflows`'s to say, and never decided here.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{MoveDown, MoveUp};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::mcp::{
    ConnectFailure, KNOWN_APPS, KnownApp, McpCommand, McpPhase, McpService, ToolKind, ToolStanding,
    service_id_for,
};
use sovra_core::workflows::{
    ActionName, BuiltinAction, CardKind, FindingKind, Hue, Step, connected_app_name, connected_tool,
};

use super::super::access::{changed_since, key_of, what_may_workflows_do};
use super::super::apps::{Closed, Thing, known_app_of, letting, quoted};
use super::super::fixes::{asks_the_app, let_in, let_words};
use super::super::look::{self, Face, TileSize};
use super::super::parts::{pressed_once, shown};
use super::super::step_words::NewStep;
use super::{EditorSubject, FieldId, StepEditor, StepEditorEvent, shortened, shortened_to};
use crate::design::{self, SovraStyled as _, TextRole};

/// The most things of one app that are listed at once. The rest are found by
/// typing.
const MOST_LISTED: usize = 60;
/// The list as it stands in an open card, for [`StepEditor::brought_into_sight`].
const IN_A_CARD: &str = "workflow-step-chooser";
/// How much of what an app says about one thing a list shows.
const MOST_SAID: usize = 120;

/// The kinds of step, in the order a person meets them.
const KINDS: [CardKind; 14] = [
    CardKind::Say,
    CardKind::Ask,
    CardKind::AskAi,
    CardKind::AiDecides,
    CardKind::Notify,
    CardKind::Note,
    CardKind::ReadFile,
    CardKind::LookInFolder,
    CardKind::MoveFile,
    CardKind::CopyFile,
    CardKind::MakeFolder,
    CardKind::Path,
    CardKind::Wait,
    CardKind::Stop,
];

/// What a kind of step is when it is chosen. `None` for what only an app does.
fn step_of(kind: CardKind) -> Option<NewStep> {
    let built_in = |action: BuiltinAction| Some(NewStep::Do(action.action_name()));
    match kind {
        CardKind::Say => built_in(BuiltinAction::ChatSay),
        CardKind::Ask => Some(NewStep::AskMeFirst),
        CardKind::Note => built_in(BuiltinAction::NoteSave),
        CardKind::Notify => built_in(BuiltinAction::NotifyShow),
        CardKind::AskAi => built_in(BuiltinAction::AiAnswer),
        CardKind::AiDecides => built_in(BuiltinAction::AiYesNo),
        CardKind::ReadFile => built_in(BuiltinAction::FilesReadText),
        CardKind::LookInFolder => built_in(BuiltinAction::FilesList),
        CardKind::CopyFile => built_in(BuiltinAction::FilesCopy),
        CardKind::MoveFile => built_in(BuiltinAction::FilesMove),
        CardKind::MakeFolder => built_in(BuiltinAction::FilesMakeFolder),
        CardKind::Path => Some(NewStep::If),
        CardKind::Wait => Some(NewStep::Wait),
        CardKind::Stop => Some(NewStep::Stop),
        CardKind::App | CardKind::Unknown => None,
    }
}

/// One line on what a kind of step does, and other words people look for it by.
const fn about_kind(kind: CardKind) -> (&'static str, &'static str) {
    match kind {
        CardKind::Say => ("Sovra writes to you in the chat", "message tell write show"),
        CardKind::Ask => (
            "Waits for your answer, then goes on",
            "question yes no approve answer check confirm",
        ),
        CardKind::AskAi => (
            "Reads a text and writes an answer",
            "summarise summarize think explain sort write",
        ),
        CardKind::AiDecides => (
            "Reads a text and says yes or no",
            "choose judge check if is it",
        ),
        CardKind::Notify => ("A small message on your screen", "alert pop up remind"),
        CardKind::Note => ("Kept with your notes in Sovra", "write down remember"),
        CardKind::ReadFile => ("Opens a file and gives its text", "open document"),
        CardKind::LookInFolder => ("Gives the files that are in it", "list files find search"),
        CardKind::MoveFile => ("To another folder", "sort put tidy"),
        CardKind::CopyFile => ("To another folder", "duplicate backup"),
        CardKind::MakeFolder => ("A new, empty one", "create new directory"),
        CardKind::Path => (
            "Goes one way or another",
            "if when only condition otherwise else branch",
        ),
        CardKind::Wait => ("A while, or until a day", "pause delay later sleep until"),
        CardKind::Stop => ("Ends the workflow and says why", "end finish quit"),
        CardKind::App | CardKind::Unknown => ("", ""),
    }
}

/// Where the person is in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Page {
    /// Every kind of step, and the apps.
    Kinds,
    /// What one connected app can do, by the service's id.
    App(String),
    /// The apps that can be connected.
    Connect,
    /// This one is being connected, or was just now and the person has not
    /// gone on.
    Joining(&'static KnownApp),
}

/// Something that can be chosen from the list, in the order the keyboard goes
/// through them.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pick {
    Kind(CardKind),
    /// Something a connected app does.
    Thing(ActionName),
    /// What one connected app can do.
    App(String),
    Connect(&'static KnownApp),
    ConnectAnApp,
    /// The words that were typed, for Sovra's helper.
    AskSovra(String),
}

/// What a person has open in the list.
pub(super) struct Chooser {
    page: Page,
    /// The app in which it is asked what workflows may do.
    access: Option<String>,
    /// The app on its way was not here before the person connected it from
    /// this list.
    joined_here: bool,
    /// The line the keyboard is on.
    at: Option<usize>,
    /// It was moved with the keys, so it has to be in sight.
    moved: bool,
    /// The keyboard waits here while what it was on makes way for another part.
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Chooser {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            page: Page::Kinds,
            access: None,
            joined_here: false,
            at: None,
            moved: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// The list is as it is when it is first opened.
    pub(super) fn close(&mut self) {
        self.go_to(Page::Kinds);
        self.joined_here = false;
    }

    fn go_to(&mut self, page: Page) {
        self.page = page;
        self.access = None;
        self.at = None;
        self.scroll.set_offset(gpui_kit::Point::default());
    }

    /// Something else was typed: the first line that matches is the one Enter
    /// takes.
    pub(super) fn looked_for(&mut self) {
        self.at = None;
        self.scroll.set_offset(gpui_kit::Point::default());
    }
}

/// How one app stands: how it is doing, in words, and what can be pressed to
/// get on. `None` when it is connected and there is nothing to say.
struct Doing {
    icon: IconName,
    words: String,
    button: Option<(&'static str, String, McpCommand)>,
    /// Only the Connections page has what this takes.
    elsewhere: bool,
}

fn doing(service: &McpService, app: &str) -> Option<Doing> {
    let id = || service.id.clone();
    if !service.enabled {
        return Some(Doing {
            icon: IconName::Pause,
            words: format!("You paused {app}, so no step can use it."),
            button: Some((
                "use-again",
                format!("Use {app} again"),
                McpCommand::SetEnabled {
                    id: id(),
                    enabled: true,
                },
            )),
            elsewhere: false,
        });
    }
    // What went wrong, unless it is only one of the fixed lines said better here.
    let because = |also: &str| {
        let said = service.message.trim();
        let fixed = said.is_empty()
            || said == ConnectFailure::SignIn.text()
            || said == service.phase.label();
        if fixed {
            also.to_owned()
        } else {
            format!("{also} {said}")
        }
    };
    match service.phase {
        McpPhase::Connected => None,
        McpPhase::Connecting => Some(Doing {
            icon: IconName::LoaderCircle,
            words: format!("Connecting to {app}\u{2026}"),
            button: None,
            elsewhere: false,
        }),
        McpPhase::NeedsSignIn => Some(Doing {
            icon: IconName::LogIn,
            words: because(&format!("{app} needs you to sign in.")),
            button: Some((
                "sign-in",
                format!("Sign in to {app}"),
                McpCommand::SignIn { id: id() },
            )),
            elsewhere: false,
        }),
        McpPhase::Saved | McpPhase::Failed => Some(Doing {
            icon: IconName::CircleAlert,
            words: because(&format!("{app} is not connected right now.")),
            button: Some((
                "again",
                format!("Connect {app} again"),
                McpCommand::Reconnect { id: id() },
            )),
            elsewhere: false,
        }),
        McpPhase::NeedsClientDetails | McpPhase::NeedsApproval => Some(Doing {
            icon: IconName::CircleAlert,
            words: format!("{app} needs something from you first."),
            button: None,
            elsewhere: true,
        }),
    }
}

/// Whether every word of `looked_for` is in one of `texts`.
fn matches(looked_for: &str, texts: &[&str]) -> bool {
    let hay = texts.join(" ").to_lowercase();
    looked_for.split_whitespace().all(|word| hay.contains(word))
}

/// The words over a few lines of the list.
fn heading(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .px(t.space.small)
        .pt(t.space.small)
        .pb(t.space.hair)
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(words.into())
        .into_any_element()
}

/// A line with a tile, a name and maybe a few words about it.
fn option(
    id: String,
    face: &Face,
    hue: Hue,
    name: &str,
    about: &str,
    on: bool,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    let b = &t.board;
    let said = if about.is_empty() {
        name.to_owned()
    } else {
        format!("{name}. {about}")
    };
    gpui_kit::Styled::rounded(
        design::button(SharedString::from(id), "", cx),
        b.tile_radius,
    )
    .ghost()
    .w_full()
    .h_auto()
    .min_h(b.option_height)
    .justify_start()
    .gap(t.space.small)
    .px(t.space.compact)
    .py(t.space.compact)
    .when(on, |row| row.bg(b.hover))
    .selected_for_reader(on)
    .accessibility_label(shown(said))
    .child(look::tile(face, hue, TileSize::Small, cx))
    .child(
        v_flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_left()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(cx.theme().foreground)
                    .child(shown(name.to_owned())),
            )
            .when(!about.is_empty(), |row| {
                row.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_left()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(shown(about.to_owned())),
                )
            }),
    )
}

/// A line of the list the keyboard can be on without having the focus itself.
trait SelectedForReader {
    fn selected_for_reader(self, on: bool) -> Self;
}

impl SelectedForReader for Button {
    fn selected_for_reader(self, on: bool) -> Self {
        // A button that is no switch says nothing; one that is on says so.
        if on { self.toggled(true) } else { self }
    }
}

/// The line under something an app does: when Sovra asks, and what the app says.
fn about_thing(thing: &Thing) -> String {
    let asks = match thing.kind {
        ToolKind::Looks => "",
        ToolKind::Changes => "Asks you every time.",
    };
    let says = if thing.about.is_empty() {
        String::new()
    } else {
        quoted(&shortened_to(&thing.about, MOST_SAID))
    };
    [asks, says.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl StepEditor {
    /// Whether the list is there to add a step, and not to change one.
    fn adds_a_step(&self) -> bool {
        matches!(self.subject, Some(EditorSubject::NewStep(_)))
    }

    fn looked_for(&self, cx: &App) -> String {
        self.text_of(&FieldId::ActionSearch, cx)
            .unwrap_or_default()
            .trim()
            .to_lowercase()
    }

    /// The apps a person can still connect: those of Sovra's own list that are
    /// not here.
    fn not_here(&self) -> impl Iterator<Item = &'static KnownApp> + '_ {
        KNOWN_APPS.iter().filter(|app| {
            let id = service_id_for(app.address);
            self.apps.service(&id).is_none()
        })
    }

    /// The kinds of step that can be chosen here: all of them for a new step,
    /// and those that do one thing for a step that does one.
    fn kinds(&self) -> impl Iterator<Item = CardKind> + '_ {
        let adds = self.adds_a_step();
        KINDS.into_iter().filter(move |kind| match step_of(*kind) {
            Some(NewStep::Do(action)) => self.apps.actions().get(&action).is_some(),
            Some(NewStep::AskMeFirst | NewStep::If | NewStep::Wait | NewStep::Stop) => adds,
            None => false,
        })
    }

    /// Everything that can be chosen now, in the order it is drawn.
    fn picks(&self, cx: &App) -> Vec<Pick> {
        let words = self.looked_for(cx);
        let searching = !words.is_empty();
        let mut picks = Vec::new();
        match &self.chooser.page {
            Page::Kinds if searching => {
                picks.extend(
                    self.kinds()
                        .filter(|kind| {
                            let (about, also) = about_kind(*kind);
                            matches(&words, &[kind.title(), about, also])
                        })
                        .map(Pick::Kind),
                );
                for service in self.apps.services() {
                    let app = connected_app_name(service);
                    if matches(&words, &[&app]) {
                        picks.push(Pick::App(service.id.clone()));
                    }
                    let room = MOST_LISTED.saturating_sub(picks.len());
                    picks.extend(
                        self.apps
                            .things(&service.id)
                            .iter()
                            .filter(|thing| {
                                thing.closed.is_none()
                                    && matches(&words, &[&thing.title, &thing.about, &app])
                            })
                            .take(room)
                            .map(|thing| Pick::Thing(thing.action.clone())),
                    );
                }
                picks.extend(
                    self.not_here()
                        .filter(|app| matches(&words, &[app.name, app.about]))
                        .map(Pick::Connect),
                );
            }
            Page::Kinds => {
                picks.extend(self.kinds().map(Pick::Kind));
                picks.extend(
                    self.apps
                        .services()
                        .iter()
                        .map(|service| Pick::App(service.id.clone())),
                );
                picks.push(Pick::ConnectAnApp);
            }
            Page::App(id) => {
                let app = self.apps.service(id).map(connected_app_name);
                let app = app.as_deref().unwrap_or_default();
                for kind in [ToolKind::Looks, ToolKind::Changes] {
                    picks.extend(
                        self.apps
                            .things(id)
                            .iter()
                            .filter(|thing| {
                                thing.kind == kind
                                    && thing.closed.is_none()
                                    && matches(&words, &[&thing.title, &thing.about, app])
                            })
                            .map(|thing| Pick::Thing(thing.action.clone())),
                    );
                }
                picks.truncate(MOST_LISTED);
            }
            Page::Connect => picks.extend(
                self.not_here()
                    .filter(|app| matches(&words, &[app.name, app.about]))
                    .map(Pick::Connect),
            ),
            Page::Joining(_) => {}
        }
        if searching
            && self.adds_a_step()
            && matches!(self.chooser.page, Page::Kinds | Page::App(_))
            && let Some(typed) = self.text_of(&FieldId::ActionSearch, cx)
        {
            picks.push(Pick::AskSovra(typed.trim().to_owned()));
        }
        picks
    }

    /// The line the keyboard is on: the one it was moved to, and while a
    /// person types the first there is.
    fn on(&self, picks: &[Pick], cx: &App) -> Option<usize> {
        let last = picks.len().checked_sub(1)?;
        match self.chooser.at {
            Some(at) => Some(at.min(last)),
            None => (!self.looked_for(cx).is_empty()).then_some(0),
        }
    }

    fn move_on(&mut self, down: bool, cx: &mut Context<Self>) {
        let picks = self.picks(cx);
        let Some(last) = picks.len().checked_sub(1) else {
            return;
        };
        self.chooser.at = Some(match (self.on(&picks, cx), down) {
            (None, true) => 0,
            (None, false) => last,
            (Some(at), true) => (at + 1).min(last),
            (Some(at), false) => at.saturating_sub(1),
        });
        self.chooser.moved = true;
        cx.notify();
    }

    /// Enter in the field over the list: takes the line that is marked.
    pub(super) fn take_marked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picks = self.picks(cx);
        if let Some(pick) = self.on(&picks, cx).and_then(|at| picks.into_iter().nth(at)) {
            self.take(&pick, window, cx);
        }
    }

    fn take(&mut self, pick: &Pick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Kind(kind) => {
                if let Some(step) = step_of(*kind) {
                    self.chosen(&step, cx);
                }
            }
            Pick::Thing(action) => self.chosen(&NewStep::Do(action.clone()), cx),
            Pick::App(id) => self.turn_to(Page::App(id.clone()), window, cx),
            Pick::ConnectAnApp => self.turn_to(Page::Connect, window, cx),
            Pick::Connect(app) => {
                self.chooser.focus.focus(window, cx);
                self.connect(app, cx);
            }
            Pick::AskSovra(words) => cx.emit(StepEditorEvent::AskSovra(words.clone())),
        }
    }

    /// Another part of the list, in the place of the one that is there.
    fn turn_to(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        // What had the keyboard goes with its page, and the keyboard stays.
        self.chooser.focus.focus(window, cx);
        self.turn(page, cx);
    }

    fn turn(&mut self, page: Page, cx: &mut Context<Self>) {
        self.fields.remove(&FieldId::ActionSearch);
        self.problems.remove(&self.key(&FieldId::Action));
        self.chooser.go_to(page);
        self.wants_focus = true;
        cx.notify();
    }

    /// Escape: goes back to the page before. Returns whether there was one.
    pub(super) fn turn_back(&mut self, cx: &mut Context<Self>) -> bool {
        match self.chooser.page {
            Page::Kinds => false,
            Page::App(_) | Page::Connect => {
                self.turn(Page::Kinds, cx);
                true
            }
            Page::Joining(_) => {
                self.turn(Page::Connect, cx);
                true
            }
        }
    }

    /// A person picked what a step does: for a new step that adds it, and for
    /// a step that is there it changes its action.
    fn chosen(&mut self, picked: &NewStep, cx: &mut Context<Self>) {
        let Some(step) = self.step_id().cloned() else {
            self.add(picked, cx);
            return;
        };
        self.fields.remove(&FieldId::ActionSearch);
        self.close_the_list();
        if let NewStep::Do(action) = picked {
            self.save_rows(None, cx);
            let (built, notice) = self.action_changed(action);
            let built = built.map(|edits| self.with_its_question(&step, edits));
            let asks = built.as_ref().is_ok_and(|edits| edits.len() > 1);
            self.send_or_say(&FieldId::Action, built, cx);
            let also = asks.then(|| {
                "Sovra asks you before this step, because it changes something.".to_owned()
            });
            let words: Vec<String> = also.into_iter().chain(notice).collect();
            self.notice = (!words.is_empty()).then(|| SharedString::from(words.join(" ")));
            self.wants_focus = true;
        }
        cx.notify();
    }

    /// Asks something of a connected app: the page that owns the editor passes
    /// it on.
    #[expect(
        clippy::unused_self,
        reason = "it is how this view says something to an app, as `Say` has every view do"
    )]
    pub(super) fn ask_app(&mut self, command: McpCommand, cx: &mut Context<Self>) {
        cx.emit(StepEditorEvent::AskApp(command));
        cx.notify();
    }

    /// Connects `app` and follows it here, in the list what a step does is
    /// chosen from.
    pub(in super::super) fn connect(&mut self, app: &'static KnownApp, cx: &mut Context<Self>) {
        self.choosing_action = self.step_id().is_some();
        self.fields.remove(&FieldId::ActionSearch);
        self.chooser.go_to(Page::Joining(app));
        let id = service_id_for(app.address);
        self.chooser.joined_here = self.apps.service(&id).is_none();
        let command = match self.apps.service(&id) {
            None => McpCommand::Connect {
                name: app.name.to_owned(),
                address: app.address.to_owned(),
                secret: None,
            },
            // It came meanwhile, from the Connections page or the chat.
            Some(service) if service.phase == McpPhase::Connected => {
                cx.notify();
                return;
            }
            Some(_) => McpCommand::Reconnect { id },
        };
        self.ask_app(command, cx);
    }

    /// The person is done with an app they connected here: its list is open to
    /// pick from, and a step that was only waiting for the app is there again
    /// as it was.
    fn connected_now(&mut self, app: &KnownApp, cx: &mut Context<Self>) {
        let id = service_id_for(app.address);
        if self.own_app() == Some(id.as_str()) {
            self.close_the_list();
            cx.notify();
            return;
        }
        self.choosing_action = self.step_id().is_some();
        self.turn(Page::App(id), cx);
    }

    /// The service the step shown is in, by its id.
    fn own_app(&self) -> Option<&str> {
        let Step::Do(step) = self.definition.find(self.step_id()?)? else {
            return None;
        };
        Some(connected_tool(&step.action)?.0)
    }

    // -----------------------------------------------------------------------
    // Drawing the list
    // -----------------------------------------------------------------------

    /// The whole list: the field, or the name of the app it is about, and what
    /// can be chosen under it.
    pub(super) fn chooser(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let page = self.chooser.page.clone();
        let picks = self.picks(cx);
        let marked = self.on(&picks, cx).and_then(|at| picks.get(at).cloned());
        let searching = !self.looked_for(cx).is_empty();
        let (top, body) = match &page {
            Page::Kinds => (
                self.search("What should happen here?", window, cx),
                if searching {
                    self.found(&picks, marked.as_ref(), cx)
                } else {
                    self.all_kinds(marked.as_ref(), cx)
                },
            ),
            Page::App(id) => {
                let service = self.apps.service(id).cloned();
                let name = service
                    .as_ref()
                    .map_or_else(|| "This app".to_owned(), connected_app_name);
                let search = self.search(&format!("What should happen in {name}?"), window, cx);
                let body = match &service {
                    Some(service) => self.in_one_app(service, &name, &picks, marked.as_ref(), cx),
                    None => vec![Self::help(
                        "workflow-step-app-gone".to_owned(),
                        "This app is not connected any more.",
                        cx,
                    )],
                };
                (
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(Self::page_name(
                            Some(&Face::of(CardKind::App, Some(&name))),
                            &name,
                            cx,
                        ))
                        .child(search)
                        .into_any_element(),
                    body,
                )
            }
            Page::Connect => {
                let search = self.search("Find an app", window, cx);
                let mut body: Vec<AnyElement> = picks
                    .iter()
                    .map(|pick| self.line_of(pick, marked.as_ref(), false, cx))
                    .collect();
                body.push(Self::somewhere_else(cx));
                (
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(Self::page_name(None, "Connect an app", cx))
                        .child(search)
                        .into_any_element(),
                    body,
                )
            }
            Page::Joining(app) => (
                Self::page_name(Some(&Face::of(CardKind::App, Some(app.name))), app.name, cx),
                vec![self.joining(app, cx)],
            ),
        };
        let notes = self.field_notes(&FieldId::Action, cx);
        // The line that was marked with the keys is drawn, and comes into sight
        // as it is.
        self.chooser.moved = false;
        v_flex()
            .id("workflow-step-chooser")
            .test_support()
            .role(Role::Group)
            .aria_label("What a step can do")
            .track_focus(&self.chooser.focus)
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_shrink_1()
            .p(t.space.small)
            .gap(t.space.small)
            // The second press of a double click falls into the list that the
            // first one opened. The keyboard stays in the field over it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count > 1 {
                        this.wants_focus = true;
                        cx.notify();
                    }
                }),
            )
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.move_on(false, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.move_on(true, cx);
            }))
            .child(div().w_full().min_w_0().flex_shrink_0().child(top))
            .children(notes)
            .child(
                v_flex()
                    .id("workflow-step-choices")
                    .test_support()
                    .role(Role::ScrollView)
                    .aria_label("What a step can do, top to bottom")
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .flex_shrink_1()
                    // What the first press of a double click opened comes under
                    // the pointer, and can hold an answer. The second one was
                    // not meant for it.
                    .capture_any_mouse_down(|event, window, cx| {
                        if event.click_count > 1 {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    })
                    .overflow_y_scroll()
                    .children(body)
                    .map(|area| design::follows_keyboard(&self.chooser.scroll, area)),
            )
            .into_any_element()
    }

    /// The field over the list.
    fn search(&mut self, asks: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let input = self.field(&FieldId::ActionSearch, "", asks, window, cx);
        if self.first_box.is_none() {
            self.first_box = Some(input.clone());
        }
        Self::frame(false, input.has_keyboard(window, cx), cx)
            .pl(t.space.small)
            .gap(t.space.hair)
            .child(
                Icon::new(IconName::Search)
                    .size(t.board.icon_small)
                    .flex_shrink_0()
                    .text_color(t.text_secondary),
            )
            .child(div().flex_1().min_w_0().child(input.draw(
                SharedString::from(FieldId::ActionSearch.dom()),
                SharedString::from(asks.to_owned()),
                super::written::Chips::default(),
                cx,
            )))
            .into_any_element()
    }

    /// The name of a page of the list, with the way back.
    fn page_name(face: Option<&Face>, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .child(
                design::quiet_icon_button(
                    "workflow-step-back",
                    IconName::ArrowLeft,
                    "Back to everything a step can do",
                    cx,
                )
                .flex_shrink_0()
                .on_click(pressed_once(cx.listener(|this, _, window, cx| {
                    this.chooser.focus.focus(window, cx);
                    this.turn_back(cx);
                })))
                .map(design::in_sight),
            )
            .children(face.map(|face| look::tile(face, Hue::App, TileSize::Small, cx)))
            .child(
                div()
                    .id("workflow-step-page")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(SharedString::from(name.to_owned()))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Item, cx)
                    .child(shown(name.to_owned())),
            )
            .into_any_element()
    }

    /// The first page: the kinds beside each other, and the apps under them.
    fn all_kinds(&self, marked: Option<&Pick>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let b = t.board.clone();
        let cell = |line: AnyElement| {
            div()
                .flex_1()
                .flex_basis(b.option_width)
                .min_w_0()
                .child(line)
        };
        let kinds: Vec<AnyElement> = self
            .kinds()
            .map(|kind| cell(self.line_of(&Pick::Kind(kind), marked, true, cx)).into_any_element())
            .collect();
        let odd = kinds.len() % 2 == 1;
        let services = self.apps.services().to_vec();
        let mut apps: Vec<AnyElement> = services
            .iter()
            .map(|service| {
                cell(self.line_of(&Pick::App(service.id.clone()), marked, true, cx))
                    .into_any_element()
            })
            .collect();
        apps.push(cell(self.line_of(&Pick::ConnectAnApp, marked, true, cx)).into_any_element());
        let odd_apps = apps.len() % 2 == 1;
        let grid = |cells: Vec<AnyElement>, odd: bool| {
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_start()
                .gap_x(t.space.compact)
                .children(cells)
                // The last one is as wide as the others and no wider.
                .when(odd, |grid| {
                    grid.child(div().flex_1().flex_basis(b.option_width).min_w_0())
                })
        };
        vec![
            grid(kinds, odd).into_any_element(),
            grid(apps, odd_apps)
                .id("workflow-step-apps")
                .test_support()
                .role(Role::Group)
                .aria_label("In your apps")
                .mt(t.space.compact)
                .pt(t.space.compact)
                .border_t_1()
                .border_color(b.line)
                .into_any_element(),
        ]
    }

    /// What was found for the words that were typed.
    fn found(
        &self,
        picks: &[Pick],
        marked: Option<&Pick>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut lines: Vec<AnyElement> = Vec::new();
        if matches!(picks, [] | [Pick::AskSovra(_)]) {
            lines.push(Self::help(
                "workflow-step-none".to_owned(),
                "No step is called that.",
                cx,
            ));
        }
        lines.extend(
            picks
                .iter()
                .map(|pick| self.line_of(pick, marked, false, cx)),
        );
        lines
    }

    /// One line that can be chosen. `short` leaves out what is said about it.
    fn line_of(
        &self,
        pick: &Pick,
        marked: Option<&Pick>,
        short: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = marked == Some(pick);
        let button = match pick {
            Pick::Kind(kind) => {
                let id = match step_of(*kind) {
                    Some(NewStep::Do(action)) => format!("workflow-step-action-{action}"),
                    Some(other) => format!("workflow-step-new-{}", other.kind().key()),
                    None => "workflow-step-new-nothing".to_owned(),
                };
                let (about, _) = about_kind(*kind);
                option(
                    id,
                    &Face::of(*kind, None),
                    kind.hue(),
                    kind.title(),
                    if short { "" } else { about },
                    on,
                    cx,
                )
            }
            Pick::Thing(action) => {
                let app = self.apps.app_of(action).unwrap_or_default();
                let (title, about) = self.apps.thing(action).map_or_else(
                    || (String::new(), String::new()),
                    |thing| (thing.title.clone(), about_thing(thing)),
                );
                let about = match self.chooser.page {
                    Page::App(_) => about,
                    Page::Kinds | Page::Connect | Page::Joining(_) => {
                        let asks = self
                            .apps
                            .thing(action)
                            .is_some_and(|thing| thing.kind == ToolKind::Changes);
                        if asks {
                            format!("In {app}. Asks you every time.")
                        } else {
                            format!("In {app}")
                        }
                    }
                };
                option(
                    format!("workflow-step-action-{action}"),
                    &Face::of(CardKind::App, Some(&app)),
                    Hue::App,
                    &title,
                    &about,
                    on,
                    cx,
                )
            }
            Pick::App(id) => {
                let service = self.apps.service(id);
                let app = service.map(connected_app_name).unwrap_or_default();
                // Only something in the way is worth a second line.
                let about = service
                    .filter(|service| doing(service, &app).is_some())
                    .map_or("", |service| {
                        if service.enabled {
                            service.phase.label()
                        } else {
                            "Paused"
                        }
                    });
                option(
                    format!("workflow-step-app-{id}"),
                    &Face::of(CardKind::App, Some(&app)),
                    Hue::App,
                    &app,
                    if about.is_empty() && !short {
                        "Everything it can do"
                    } else {
                        about
                    },
                    on,
                    cx,
                )
            }
            Pick::ConnectAnApp => option(
                "workflow-step-connect-app".to_owned(),
                &Face::Icon(IconName::Plus),
                Hue::Flow,
                "Connect an app",
                "",
                on,
                cx,
            ),
            Pick::Connect(app) => option(
                format!("workflow-step-connect-{}", key_of(app)),
                &Face::of(CardKind::App, Some(app.name)),
                Hue::App,
                &format!("Connect {}", app.name),
                app.about,
                on,
                cx,
            ),
            Pick::AskSovra(words) => option(
                "workflow-step-ask-sovra".to_owned(),
                &Face::Icon(IconName::Sparkles),
                Hue::Ai,
                &format!("Ask Sovra to add \u{201c}{}\u{201d}", shortened(words)),
                "",
                on,
                cx,
            ),
        };
        let picked = pick.clone();
        let line = button.on_click(pressed_once(cx.listener(move |this, _, window, cx| {
            this.take(&picked, window, cx);
        })));
        let scroll = self.chooser.scroll.clone();
        div()
            .relative()
            .w_full()
            .min_w_0()
            .when(on && self.chooser.moved, |row| {
                row.child(design::sight_probe(move |sight, window, _| {
                    let moved = design::scroll_by(&scroll, sight.into_view());
                    if moved != gpui_kit::Pixels::ZERO {
                        window.on_next_frame(|window, _| window.refresh());
                    }
                }))
            })
            .child(line.map(design::in_sight))
            .into_any_element()
    }

    /// Everything one app can do, those that look before those that change
    /// things.
    fn in_one_app(
        &self,
        service: &McpService,
        app: &str,
        picks: &[Pick],
        marked: Option<&Pick>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let dom = format!("workflow-step-app-{}", service.id);
        let words = self.looked_for(cx);
        let mut lines: Vec<AnyElement> = Vec::new();
        lines.extend(Self::how_it_is_doing(&dom, service, app, cx));
        if service.tools.is_empty() {
            if service.phase == McpPhase::Connected {
                lines.push(Self::help(
                    format!("{dom}-nothing"),
                    &format!("{app} is connected, and offers nothing a step can do."),
                    cx,
                ));
            }
            return lines;
        }
        let things: Vec<&Thing> = self
            .apps
            .things(&service.id)
            .iter()
            .filter(|thing| matches(&words, &[&thing.title, &thing.about, app]))
            .collect();
        let mut listed = 0;
        for kind in [ToolKind::Looks, ToolKind::Changes] {
            let of_kind: Vec<&&Thing> = things.iter().filter(|thing| thing.kind == kind).collect();
            if of_kind.is_empty() {
                continue;
            }
            lines.push(heading(
                match kind {
                    ToolKind::Looks => "Looks things up",
                    ToolKind::Changes => "Changes things. Sovra asks you every time.",
                },
                cx,
            ));
            // One reason for all of them, said once, with the way to allow them.
            let may_not = of_kind.iter().any(|thing| {
                matches!(
                    thing.closed,
                    Some(Closed::Standing(ToolStanding::NotAllowed(_)))
                )
            });
            if may_not {
                lines.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(t.space.small)
                        .child(Self::let_them(&dom, service, app, kind, cx))
                        .into_any_element(),
                );
            }
            for thing in of_kind {
                match &thing.closed {
                    None => {
                        let pick = Pick::Thing(thing.action.clone());
                        if picks.contains(&pick) {
                            listed += 1;
                            lines.push(self.line_of(&pick, marked, false, cx));
                        }
                    }
                    Some(closed) if listed < MOST_LISTED => {
                        listed += 1;
                        lines.push(Self::closed_thing(thing, closed, service, app, cx));
                    }
                    Some(_) => {}
                }
            }
        }
        let left_out = things.len().saturating_sub(listed);
        if left_out > 0 {
            lines.push(Self::help(
                format!("{dom}-more"),
                &format!("There are {left_out} more. Type a word above to find one."),
                cx,
            ));
        }
        if things.is_empty() {
            lines.push(Self::help(
                "workflow-step-none".to_owned(),
                &format!("Nothing in {app} is called that."),
                cx,
            ));
        }
        if let Some(Pick::AskSovra(typed)) = picks.last() {
            lines.push(self.line_of(&Pick::AskSovra(typed.clone()), marked, false, cx));
        }
        lines.push(self.what_may_they_do(&dom, service, app, cx));
        lines
    }

    /// Opens the question what workflows may do in the app `id`, at the end of
    /// its list.
    fn ask_what_they_may_do(&mut self, id: &str) {
        self.chooser.access = Some(id.to_owned());
        self.opened = Some(format!("workflow-step-app-{id}-access").into());
    }

    /// The question what workflows may do in an app, behind one quiet line.
    fn what_may_they_do(
        &self,
        dom: &str,
        service: &McpService,
        app: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let asked = self.chooser.access.as_deref() == Some(service.id.as_str());
        let toggles = service.id.clone();
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .mt(t.space.compact)
            .pt(t.space.compact)
            .px(t.space.small)
            .gap(t.space.small)
            .border_t_1()
            .border_color(t.board.line)
            .child(
                Self::quiet(
                    format!("{dom}-may"),
                    if asked {
                        IconName::ChevronDown
                    } else {
                        IconName::ShieldCheck
                    },
                    format!("What may workflows do in {app}?"),
                    cx,
                )
                .toggled(asked)
                .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                    if asked {
                        this.chooser.access = None;
                    } else {
                        this.ask_what_they_may_do(&toggles);
                    }
                    cx.notify();
                })))
                .map(design::in_sight),
            )
            .when(asked, |block| {
                let id = format!("{dom}-access");
                block.child(
                    div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .children(self.brought_into_sight(&id, Some(&self.chooser.scroll), cx))
                        .child(what_may_workflows_do(
                            &id,
                            format!("What may workflows do in {app}?"),
                            service,
                            Self::ask_app,
                            cx,
                        )),
                )
            })
            .into_any_element()
    }

    /// How an app that is not simply connected is doing, with what gets on
    /// with it.
    fn how_it_is_doing(
        dom: &str,
        service: &McpService,
        app: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let Doing {
            icon,
            words,
            button,
            elsewhere,
        } = doing(service, app)?;
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .p(t.space.small)
                .child(Self::line(
                    format!("{dom}-doing"),
                    icon,
                    None,
                    words,
                    Role::Status,
                    cx,
                ))
                .children(button.map(|(key, words, command)| {
                    design::button(SharedString::from(format!("{dom}-{key}")), words, cx)
                        .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                            this.ask_app(command.clone(), cx);
                        })))
                        .map(design::in_sight)
                }))
                .children(elsewhere.then(|| Self::open_connections(format!("{dom}-elsewhere"), cx)))
                .into_any_element(),
        )
    }

    /// Why a whole kind of thing is closed, with the button that allows it.
    fn let_them(
        dom: &str,
        service: &McpService,
        app: &str,
        kind: ToolKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let (key, words) = match kind {
            ToolKind::Looks => (
                "let-look",
                format!("Workflows may not look things up in {app} yet."),
            ),
            ToolKind::Changes => (
                "let-change",
                format!("Workflows may not change things in {app} yet."),
            ),
        };
        let now = &service.workflows;
        let access = match kind {
            ToolKind::Looks => letting(service, true, now.change),
            ToolKind::Changes => letting(service, now.look, true),
        };
        let id = service.id.clone();
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.hair)
            .child(Self::line(
                format!("{dom}-{key}-why"),
                IconName::Lock,
                None,
                words,
                Role::Note,
                cx,
            ))
            .child(
                Self::fix_button(
                    format!("{dom}-{key}"),
                    IconName::LockOpen,
                    let_words(kind, app),
                    cx,
                )
                .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                    this.ask_app(
                        McpCommand::LetWorkflows {
                            id: id.clone(),
                            access: access.clone(),
                        },
                        cx,
                    );
                })))
                .map(design::in_sight),
            )
            .into_any_element()
    }

    /// Something no step can use now: its name, why, and the way to allow it
    /// where that is about it alone.
    fn closed_thing(
        thing: &Thing,
        closed: &Closed,
        service: &McpService,
        app: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let dom = format!("workflow-step-closed-{}", thing.action);
        // Those of a kind that is not allowed have their reason over them.
        let (why, look_at_it) = match closed {
            Closed::CannotGive(why) => (Some(format!("No step can use this: {why}.")), false),
            Closed::Standing(ToolStanding::Changed) => (
                Some(format!(
                    "{app} changed what this does since you let workflows use it."
                )),
                true,
            ),
            Closed::Standing(ToolStanding::New) => (
                Some(format!(
                    "{app} added this after you said what workflows may do."
                )),
                true,
            ),
            Closed::Standing(ToolStanding::SwitchedOff) => (
                Some(
                    "You switched this off under Connections, for chats and for workflows."
                        .to_owned(),
                ),
                false,
            ),
            Closed::Standing(
                ToolStanding::NotAllowed(_)
                | ToolStanding::Paused
                | ToolStanding::Gone
                | ToolStanding::Allowed(_),
            ) => (None, false),
        };
        let said = SharedString::from(format!(
            "{}. Cannot be chosen now. {}",
            thing.title,
            why.as_deref().unwrap_or_default()
        ));
        let toggles = service.id.clone();
        let switched_off = *closed == Closed::Standing(ToolStanding::SwitchedOff);
        let on_again = connected_tool(&thing.action)
            .filter(|_| switched_off)
            .map(|(id, tool)| McpCommand::SetToolEnabled {
                id: id.to_owned(),
                tool: tool.to_owned(),
                enabled: true,
            });
        v_flex()
            .id(SharedString::from(dom.clone()))
            .test_support()
            .role(Role::Group)
            .aria_label(said)
            .w_full()
            .min_w_0()
            .items_start()
            .px(t.space.compact)
            .py(t.space.compact)
            .gap(t.space.hair)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .text_color(t.text_secondary)
                    .child(look::tile(
                        &Face::Icon(IconName::Lock),
                        Hue::Flow,
                        TileSize::Small,
                        cx,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .sovra_text(TextRole::Body, cx)
                                    .text_color(t.text_secondary)
                                    .child(shown(thing.title.clone())),
                            )
                            .children(why.map(|why| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(t.text_secondary)
                                    .child(shown(why))
                            })),
                    ),
            )
            .children(look_at_it.then(|| {
                Self::fix_button(
                    format!("{dom}-look"),
                    IconName::Eye,
                    "Look at what changed",
                    cx,
                )
                .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                    this.ask_what_they_may_do(&toggles);
                    cx.notify();
                })))
                .map(design::in_sight)
            }))
            .children(on_again.map(|command| {
                Self::fix_button(
                    format!("{dom}-on"),
                    IconName::LockOpen,
                    "Switch it on again",
                    cx,
                )
                .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                    this.ask_app(command.clone(), cx);
                })))
                .map(design::in_sight)
            }))
            .into_any_element()
    }

    /// Where an app that is not in Sovra's list is added.
    fn somewhere_else(cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .mt(t.space.compact)
            .pt(t.space.small)
            .px(t.space.small)
            .border_t_1()
            .border_color(t.board.line)
            .child(Self::help(
                "workflow-step-known-other".to_owned(),
                "Your app is not here? If it gave you an address for connecting it, add that \
                 under Connections.",
                cx,
            ))
            .child(Self::open_connections(
                "workflow-step-known-elsewhere".to_owned(),
                cx,
            ))
            .into_any_element()
    }

    fn open_connections(id: String, cx: &mut Context<Self>) -> AnyElement {
        Self::fix_button(id, IconName::ArrowRight, "Open Connections", cx)
            .on_click(pressed_once(cx.listener(|_, _, _, cx| {
                cx.emit(StepEditorEvent::OpenConnections);
            })))
            .map(design::in_sight)
            .into_any_element()
    }

    /// An app on its way: what Sovra does, what the person has to do, and once
    /// it is there, what workflows may do in it.
    fn joining(&self, app: &'static KnownApp, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let name = app.name;
        let id = service_id_for(app.address);
        let service = self.apps.service(&id).cloned();
        let connected = service
            .as_ref()
            .is_some_and(|service| service.enabled && service.phase == McpPhase::Connected);
        let signing_in = service
            .as_ref()
            .is_some_and(|service| service.enabled && service.phase == McpPhase::NeedsSignIn);
        let (icon, words) = match &service {
            // The answer to a request that was not taken up is a line of its own.
            None => match self.apps.notice() {
                Some(notice) => (IconName::CircleAlert, notice.to_owned()),
                None => (IconName::LoaderCircle, format!("Asking {name}\u{2026}")),
            },
            Some(_) if connected => (IconName::CircleCheck, format!("{name} is connected.")),
            Some(service) if signing_in => {
                let went_wrong = Some(service.message.trim())
                    .filter(|said| !said.is_empty() && *said != ConnectFailure::SignIn.text())
                    .map(|said| format!(" {said}"))
                    .unwrap_or_default();
                (
                    IconName::LogIn,
                    format!(
                        "Sign in to {name} on the page that opened in your browser, then come \
                         back here.{went_wrong}"
                    ),
                )
            }
            Some(service) => match doing(service, name) {
                Some(doing) => (doing.icon, doing.words),
                None => (IconName::CircleCheck, format!("{name} is connected.")),
            },
        };
        let button = service
            .as_ref()
            .filter(|_| !connected)
            .and_then(|service| doing(service, name))
            .and_then(|doing| doing.button)
            .map(|(key, words, command)| {
                let words = if signing_in {
                    "Open the sign-in page again".to_owned()
                } else {
                    words
                };
                (key, words, command)
            });
        let elsewhere = service
            .as_ref()
            .and_then(|service| doing(service, name))
            .is_some_and(|doing| doing.elsewhere);
        let started = service.is_some();
        v_flex()
            .id("workflow-step-joining")
            .test_support()
            .role(Role::Group)
            .aria_label(SharedString::from(format!("Connecting {name}")))
            .w_full()
            .min_w_0()
            .px(t.space.small)
            .pb(t.space.small)
            .gap(t.space.medium)
            .child(Self::line(
                "workflow-step-joining-state".to_owned(),
                icon,
                connected.then_some(t.board.done),
                words,
                Role::Status,
                cx,
            ))
            .children(service.as_ref().filter(|_| connected).map(|service| {
                what_may_workflows_do(
                    "workflow-step-joined-access",
                    format!("What may workflows do in {name}?"),
                    service,
                    Self::ask_app,
                    cx,
                )
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .when(connected, |row| {
                        row.child(
                            design::primary_button("workflow-step-joined", "Go on", cx)
                                .accessibility_label(SharedString::from(format!(
                                    "Go on to what the step does in {name}"
                                )))
                                .on_click(pressed_once(cx.listener(move |this, _, window, cx| {
                                    this.chooser.focus.focus(window, cx);
                                    this.connected_now(app, cx);
                                })))
                                .map(design::in_sight),
                        )
                    })
                    .children(button.map(|(key, words, command)| {
                        design::button(
                            SharedString::from(format!("workflow-step-joining-{key}")),
                            words,
                            cx,
                        )
                        .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                            this.ask_app(command.clone(), cx);
                        })))
                        .map(design::in_sight)
                    }))
                    .children(elsewhere.then(|| {
                        Self::open_connections("workflow-step-joining-elsewhere".to_owned(), cx)
                    }))
                    .when(!connected, |row| {
                        row.child(
                            design::button("workflow-step-joining-stop", "Never mind", cx)
                                .ghost()
                                .accessibility_label(SharedString::from(format!(
                                    "Do not connect {name}"
                                )))
                                .on_click(pressed_once(cx.listener(move |this, _, window, cx| {
                                    // Half a connection is of no use to
                                    // anybody. One that was here before has
                                    // been used, and stays.
                                    if started && this.chooser.joined_here {
                                        this.ask_app(
                                            McpCommand::Remove {
                                                id: service_id_for(app.address),
                                            },
                                            cx,
                                        );
                                    }
                                    this.turn_to(Page::Connect, window, cx);
                                })))
                                .map(design::in_sight),
                        )
                    }),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // What a step that is there does
    // -----------------------------------------------------------------------

    /// Why the app step shown cannot do its work now, with what puts it right.
    /// `None` when nothing is in its way.
    pub(super) fn in_its_way(
        &self,
        action: &ActionName,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let service = self.apps.service_of(action)?.clone();
        let app = connected_app_name(&service);
        let (_, tool) = connected_tool(action)?;
        let standing = service.standing_in_workflows(tool);
        // The finding over the step says what is not allowed and has the
        // button for it.
        let said = self
            .findings()
            .iter()
            .any(|finding| finding.kind == FindingKind::NotAllowed);
        let doing = if said && !service.enabled {
            None
        } else {
            Self::how_it_is_doing("workflow-step-does-app", &service, &app, cx)
        };
        let way = match standing {
            ToolStanding::NotAllowed(_) | ToolStanding::SwitchedOff if said => None,
            ToolStanding::Allowed(_) | ToolStanding::Gone | ToolStanding::Paused => None,
            ToolStanding::Changed | ToolStanding::New => {
                changed_since("workflow-step-does", &service, Self::ask_app, cx)
            }
            ToolStanding::NotAllowed(kind) => Some(Self::let_them(
                "workflow-step-does",
                &service,
                &app,
                kind,
                cx,
            )),
            ToolStanding::SwitchedOff => {
                let fix = let_in(self.step_id()?, action, &self.apps)?;
                let command = asks_the_app(&fix, &self.apps)?;
                Some(
                    Self::fix_button(
                        "workflow-step-does-on",
                        IconName::LockOpen,
                        "Switch it on again",
                        cx,
                    )
                    .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                        this.ask_app(command.clone(), cx);
                    })))
                    .map(design::in_sight)
                    .into_any_element(),
                )
            }
        };
        (doing.is_some() || way.is_some()).then(|| {
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .children(doing)
                .children(way)
                .into_any_element()
        })
    }

    /// What the step does, as one thing to press, with its app before it when
    /// it is in one, and the list to choose something else from once it is.
    pub(super) fn what_it_does(
        &mut self,
        action: &ActionName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let b = t.board.clone();
        let mut parts = Vec::new();
        let in_an_app = connected_tool(action).is_some();
        let app = self
            .apps
            .app_of(action)
            .or_else(|| known_app_of(action).map(|app| app.name.to_owned()));
        let thing = self.apps.thing(action).cloned();
        let kind = CardKind::of_action(action);
        let what = if in_an_app {
            thing
                .as_ref()
                .map_or_else(|| "Nothing yet".to_owned(), |thing| thing.title.clone())
        } else {
            kind.title().to_owned()
        };
        let name = app
            .clone()
            .unwrap_or_else(|| "An app that is not connected here".to_owned());
        let row = |id: &'static str,
                   over: &'static str,
                   words: String,
                   face: Option<Face>,
                   cx: &mut Context<Self>| {
            let other_app = id == "workflow-step-which-app";
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(Self::label(over, cx))
                .child(
                    gpui_kit::Styled::rounded(design::button(id, "", cx), b.field_radius)
                        .ghost()
                        .w_full()
                        .h_auto()
                        .min_h(b.field_height)
                        .px(t.space.compact)
                        .py(t.space.compact)
                        .justify_start()
                        .border_1()
                        .border_color(b.wire_ink)
                        .bg(b.canvas)
                        .accessibility_label(shown(format!("{over}: {words}. Choose another")))
                        .children(face.map(|face| {
                            let hue = if in_an_app { Hue::App } else { kind.hue() };
                            look::tile(&face, hue, TileSize::Small, cx)
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_left()
                                .font_weight(FontWeight::NORMAL)
                                .child(shown(words)),
                        )
                        .child(
                            Icon::new(IconName::ChevronDown)
                                .size(b.icon_small)
                                .flex_shrink_0()
                                .text_color(t.text_secondary),
                        )
                        .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                            if this.choosing_action {
                                this.close_the_list();
                            } else {
                                this.choose_what_it_does(other_app);
                            }
                            cx.notify();
                        })))
                        .map(design::in_sight),
                )
                .child(design::label_in_sight())
                .into_any_element()
        };
        if in_an_app {
            parts.push(row(
                "workflow-step-which-app",
                "Which app",
                name.clone(),
                Some(Face::of(CardKind::App, app.as_deref())),
                cx,
            ));
        }
        let face = (!in_an_app).then(|| Face::of(kind, None));
        parts.push(row(
            "workflow-step-change-action",
            "What it does",
            what,
            face,
            cx,
        ));
        if in_an_app {
            let help = match (&thing, self.apps.service_of(action)) {
                (Some(thing), _) if thing.about.is_empty() => None,
                (Some(thing), _) => Some(format!("{name} says: {}", quoted(&thing.about))),
                (None, Some(_)) => Some(format!(
                    "{name} does not offer what this step did any more. Choose something else."
                )),
                (None, None) if app.is_some() => Some(format!(
                    "{name} is not connected here, so this step cannot do its work. Connect it, \
                     or choose something else."
                )),
                (None, None) => Some(
                    "The app this step uses is not connected here. Connect it under Connections, \
                     or choose something else."
                        .to_owned(),
                ),
            };
            parts.extend(
                help.map(|help| Self::help("workflow-step-does-help".to_owned(), &help, cx)),
            );
        }
        if self.choosing_action {
            let before = self.first_box.take();
            let list = self.chooser(window, cx);
            // The keyboard goes to the field over the list while it is open.
            self.first_box = self.first_box.take().or(before);
            parts.push(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .children(self.brought_into_sight(IN_A_CARD, None, cx))
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .max_h(b.picker_height)
                            .overflow_hidden()
                            .rounded(b.card_radius)
                            .border_1()
                            .border_color(b.line)
                            .bg(b.raise)
                            .child(list),
                    )
                    .into_any_element(),
            );
        } else {
            parts.extend(self.field_notes(&FieldId::Action, cx));
        }
        parts
    }

    /// Opens the list of what a step can do on the app the step shown is in,
    /// or on everything there is so that another can be chosen.
    fn choose_what_it_does(&mut self, other_app: bool) {
        let own = self.own_app().map(str::to_owned);
        self.close_the_list();
        self.choosing_action = true;
        self.opened = Some(IN_A_CARD.into());
        self.wants_focus = true;
        if let Some(own) = own.filter(|own| !other_app && self.apps.service(own).is_some()) {
            self.chooser.go_to(Page::App(own));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::workflows::pickable_actions;

    #[test]
    fn everything_a_step_could_do_is_in_the_list_once() {
        // A new kind of step that is not in the list could never be added.
        for pick in pickable_actions() {
            let action = pick.action.action_name();
            let listed = KINDS
                .into_iter()
                .filter(|kind| step_of(*kind) == Some(NewStep::Do(action.clone())))
                .count();
            assert_eq!(listed, 1, "{}", pick.title);
            assert!(KINDS.contains(&CardKind::of_action(&action)));
        }
        for other in [
            NewStep::AskMeFirst,
            NewStep::If,
            NewStep::Wait,
            NewStep::Stop,
        ] {
            let listed = KINDS
                .into_iter()
                .filter(|kind| step_of(*kind).as_ref() == Some(&other))
                .count();
            assert_eq!(listed, 1, "{other:?}");
        }
    }

    #[test]
    fn a_kind_is_found_by_the_words_people_use_for_it() {
        for (typed, kind) in [
            ("ask", CardKind::Ask),
            ("message", CardKind::Say),
            ("if", CardKind::Path),
            ("condition", CardKind::Path),
            ("remind", CardKind::Notify),
            ("summarise", CardKind::AskAi),
            ("delay", CardKind::Wait),
            ("list files", CardKind::LookInFolder),
        ] {
            let (about, also) = about_kind(kind);
            assert!(
                matches(typed, &[kind.title(), about, also]),
                "{typed} finds {kind:?}"
            );
        }
    }
}
