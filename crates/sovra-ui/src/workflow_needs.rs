//! What a plan or a message needs of the person's other apps, where they are: a line for
//! each app with how far it is, the one button that takes it further, and what workflows
//! may do in it.
//!
//! What is needed and how far it is comes from [`Needs`], worked out from the connections
//! as this window knows them, each time it is drawn. A press sends the same command that
//! the Connections page sends, with an address from Sovra's own list, and what comes of it
//! arrives as the same event. So the two always say the same, and nothing here can connect
//! an app that Sovra does not know.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};
use sovra_core::mcp::{
    KnownApp, MAX_SERVICES, McpCommand, McpEvent, McpPhase, McpService, app_named,
    check_service_address, service_id_for,
};
use sovra_core::workflow_builder::{AppNeed, AppsInChat, AskedInChat, NeedState, Needs, PlanCard};
use sovra_core::{CatalogueKind, Command};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::service_connect_view::{AddMode, FULL_TEXT};
use crate::shell::Shell;
use crate::workflow_panel::parts::{self, Tone};
use crate::workflow_plan_card;

const NOT_READY: &str = "Sovra is not ready yet. Try again shortly.";
/// The two choices, as the Connections page has them.
const LOOK: &str = "Look things up";
const CHANGE: &str = "Change things (Sovra asks you every time)";

/// What a window keeps for the apps its chats need. None of it says how far an app is.
pub(crate) struct AppsOnScreen {
    /// The list of connections has been heard. Before that nobody can say that an app is
    /// not connected.
    heard: bool,
    /// The connections whose own sign-in page was opened, and that still wait for it.
    opened: BTreeSet<String>,
    in_chat: AppsInChat,
    /// What the chat on screen shows under its messages.
    pub(crate) shown: Option<AskedInChat>,
    /// Why a press on an app's button did nothing, by the app.
    problem: Option<(String, &'static str)>,
    /// Holds the keyboard for the chat's own part when the button that had it goes.
    focus: FocusHandle,
}

/// Where the part is drawn.
#[derive(Clone)]
pub(crate) enum Place {
    /// On the card of a plan.
    Plan(workflow_plan_card::Place, Rc<PlanCard>),
    /// Under the messages of the chat.
    Chat,
}

impl Place {
    /// The name of one control, for the `at`th app here.
    fn id(&self, name: &str, at: usize) -> SharedString {
        match self {
            Self::Plan(place, _) => format!("workflow-need-{name}-{}-{at}", place.widget),
            Self::Chat => format!("workflow-need-{name}-chat-{at}"),
        }
        .into()
    }
}

/// What the button of an app does.
#[derive(Clone)]
enum Press {
    Connect(&'static KnownApp),
    SignIn(String),
    Resume(String),
    TryAgain(String),
    /// Opens the page of the connected apps.
    Connections,
    /// Opens it where a person gives an address themselves.
    AddByHand,
}

impl AppsOnScreen {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            heard: false,
            opened: BTreeSet::new(),
            in_chat: AppsInChat::default(),
            shown: None,
            problem: None,
            focus: cx.focus_handle(),
        }
    }

    /// What `card` needs now, with the assumptions that stand.
    pub(crate) fn needs_of(
        &self,
        shell: &Shell,
        card: &PlanCard,
        standing: &[&str],
        cx: &App,
    ) -> Needs {
        if !self.heard {
            return Needs::default();
        }
        card.needs(standing, services(shell, cx), &self.opened)
    }

    fn apply(&mut self, event: &McpEvent) -> bool {
        match event {
            McpEvent::Loaded(state) => {
                self.heard = true;
                self.opened.retain(|id| {
                    state
                        .service(id)
                        .is_some_and(|service| service.phase == McpPhase::NeedsSignIn)
                });
            }
            McpEvent::Upsert(service) => {
                if service.phase != McpPhase::NeedsSignIn {
                    self.opened.remove(&service.id);
                }
            }
            McpEvent::Removed { id } => {
                self.opened.remove(id);
            }
            McpEvent::OpenSignIn { service_id, .. } => {
                self.opened.insert(service_id.clone());
            }
            McpEvent::Notice(_)
            | McpEvent::LocalService(_)
            | McpEvent::ToolResult { .. }
            | McpEvent::RaspberryPiPairing(_)
            | McpEvent::RaspberryPiDiscovery(_) => return false,
        }
        self.problem = None;
        true
    }
}

fn services<'a>(shell: &'a Shell, cx: &'a App) -> &'a [McpService] {
    &shell.models.read(cx).services.services
}

impl Shell {
    /// A connection changed: what the chat says about it is drawn again.
    pub(crate) fn apps_heard(&mut self, event: &McpEvent, cx: &mut Context<Self>) {
        if self.chat.apps.apply(event) {
            self.chat.remeasure_apps(&self.state);
            self.refresh_transcript(cx);
        }
    }

    /// Works out what the chat on screen shows under its messages.
    pub(crate) fn follow_apps_in_chat(&mut self, cx: &App) {
        let beside = self
            .state
            .workflow_beside
            .as_ref()
            .is_some_and(|(chat, _)| *chat == self.state.session_id)
            || sovra_core::workflow_chat::is_workflow_chat(&self.state.session_id);
        let (apps, services) = (&mut self.chat.apps, &self.models.read(cx).services.services);
        let now = if apps.heard {
            apps.in_chat
                .now(&self.state.messages, beside, services, &apps.opened)
        } else {
            None
        };
        if apps.shown != now {
            apps.shown = now;
            self.chat.remeasure_apps(&self.state);
        }
    }

    fn app_pressed(
        &mut self,
        (press, app): (&Press, &str),
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = match press {
            Press::Connect(known) => {
                let there = services(self, cx);
                let id = service_id_for(known.address);
                if there.len() >= MAX_SERVICES && !there.iter().any(|one| one.id == id) {
                    self.app_problem(app, FULL_TEXT, cx);
                    return;
                }
                McpCommand::Connect {
                    name: known.name.to_owned(),
                    address: known.address.to_owned(),
                    secret: None,
                }
            }
            Press::SignIn(id) => McpCommand::SignIn { id: id.clone() },
            Press::Resume(id) => McpCommand::SetEnabled {
                id: id.clone(),
                enabled: true,
            },
            Press::TryAgain(id) => McpCommand::Reconnect { id: id.clone() },
            Press::Connections => {
                self.present_connections(Some(CatalogueKind::WebAddress), false, window, cx);
                return;
            }
            Press::AddByHand => {
                self.present_connections(Some(CatalogueKind::WebAddress), false, window, cx);
                let app = app.to_owned();
                self.models.update(cx, |models, cx| {
                    models.services_screen.mode = AddMode::Web;
                    // What the person began to write there is theirs.
                    if models.service_name.read(cx).value().is_empty() {
                        models
                            .service_name
                            .update(cx, |name, cx| name.set_value(app, window, cx));
                    }
                    cx.notify();
                });
                return;
            }
        };
        self.tell_connections(app, command, cx);
        match place {
            Place::Plan(_, card) => self.keep_plan_in_focus(card, window, cx),
            Place::Chat => self.chat.apps.focus.focus(window, cx),
        }
    }

    fn tell_connections(&mut self, app: &str, command: McpCommand, cx: &mut Context<Self>) {
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Mcp(command))
            .is_ok();
        if !sent {
            self.app_problem(app, NOT_READY, cx);
        }
    }

    fn app_problem(&mut self, app: &str, why: &'static str, cx: &mut Context<Self>) {
        self.chat.apps.problem = Some((app.to_owned(), why));
        self.chat.remeasure_apps(&self.state);
        self.refresh_transcript(cx);
    }
}

/// What the message of the person needs, under everything in the chat.
pub(crate) fn render_in_chat(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let asked = shell.chat.apps.shown.as_ref()?;
    let part = render(&asked.needs, &Place::Chat, shell, cx);
    let again = asked.again.clone().map(|message| {
        design::primary_button("workflow-need-go-on", "Go on with it", cx)
            .accessibility_label("Go on with what you asked for")
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.send_prompt_text(&message, window, cx);
                shell.return_to_message_box(window, cx);
            }))
            .map(design::in_sight)
    });
    Some(
        v_flex()
            .id("workflow-needs-chat-card")
            .track_focus(&shell.chat.apps.focus)
            .tab_stop(false)
            .w_full()
            .min_w_0()
            .max_w(t.layout.card_max_width)
            .items_start()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(part)
            .children(again)
            .into_any_element(),
    )
}

/// A line for each app that is needed.
pub(crate) fn render(
    needs: &Needs,
    place: &Place,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let title = match place {
        Place::Plan(..) => "What it needs",
        Place::Chat => "Your apps",
    };
    let rows: Vec<AnyElement> = needs
        .iter()
        .enumerate()
        .map(|(at, need)| app(need, (place, at), shell, cx))
        .collect();
    v_flex()
        .id(place.id("all", 0))
        .test_support()
        .role(Role::Group)
        .aria_label(title)
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(parts::heading(place.id("title", 0), title, cx))
        .children(rows)
        .into_any_element()
}

/// One app: how far it is, what else there is to know, its button, and what workflows may
/// do in it.
fn app(
    need: &AppNeed,
    (place, at): (&Place, usize),
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let service = need
        .service
        .as_deref()
        .and_then(|id| services(shell, cx).iter().find(|service| service.id == id))
        .cloned();
    let icon = match need.state {
        NeedState::Connecting | NeedState::InTheBrowser => IconName::LoaderCircle,
        NeedState::Ready => IconName::Check,
        NeedState::NoKnownAddress
        | NeedState::Failed(_)
        | NeedState::NothingThere
        | NeedState::Changed => IconName::TriangleAlert,
        NeedState::NotConnected(_)
        | NeedState::SignIn
        | NeedState::Paused
        | NeedState::MoreFromThePerson
        | NeedState::MayDoNothing => IconName::Info,
    };
    let problem = shell
        .chat
        .apps
        .problem
        .as_ref()
        .filter(|(app, _)| *app == need.app)
        .map(|(_, why)| *why);
    let note = |name: &str, text: String, cx: &App| {
        parts::words(
            place.id(name, at),
            text,
            Role::Note,
            TextRole::Caption,
            Tone::Quiet,
            cx,
        )
    };
    let more = v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.compact)
        .child(parts::said(
            place.id("state", at),
            need.words(),
            Role::Status,
            Tone::Plain,
            cx,
        ))
        .children(about(need).map(|text| note("about", text, cx)))
        .children(where_it_is(need).map(|text| note("at", text, cx)))
        .children(
            problem
                .map(|why| parts::said(place.id("problem", at), why, Role::Alert, Tone::Plain, cx)),
        )
        .children(buttons(need, (place, at), cx))
        .children(
            service
                .filter(|_| need.can_choose())
                .map(|service| choices(need, &service, (place, at), cx)),
        );
    h_flex()
        .id(place.id("app", at))
        .test_support()
        .role(Role::Group)
        .aria_label(parts::shown(need.name.clone()))
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(design::status_icon(icon, |icon| {
            icon.size(t.layout.icon_small)
                .flex_shrink_0()
                .text_color(t.text_secondary)
        }))
        .child(div().flex_1().min_w_0().child(more))
        .into_any_element()
}

/// What else a person has to know before they press.
fn about(need: &AppNeed) -> Option<String> {
    let name = &need.name;
    match &need.state {
        NeedState::NotConnected(app) => {
            let at = check_service_address(app.address)
                .map_or_else(|_| app.address.to_owned(), |address| address.host);
            Some(format!(
                "Sovra uses {name}'s official address, {at}. You sign in on {name}'s own page in \
                 your browser."
            ))
        }
        NeedState::NoKnownAddress => Some(format!(
            "It never guesses one. If {name} or your workplace gave you an address for this, you \
             can add it yourself."
        )),
        NeedState::Ready if need.changed > 0 => Some(format!(
            "{name} changed some of what it can do. No workflow uses that part until you have \
             looked at it."
        )),
        NeedState::Connecting
        | NeedState::InTheBrowser
        | NeedState::SignIn
        | NeedState::Paused
        | NeedState::MoreFromThePerson
        | NeedState::Failed(_)
        | NeedState::NothingThere
        | NeedState::MayDoNothing
        | NeedState::Changed
        | NeedState::Ready => None,
    }
}

/// Where a connection is, when it is not at an address Sovra checked: a name is easily
/// given, and says nothing of who is behind it.
fn where_it_is(need: &AppNeed) -> Option<String> {
    let at = need.at.as_ref()?;
    Some(if app_named(&need.app).is_some() {
        format!(
            "It is at {at}, which is not {}'s official address.",
            need.app
        )
    } else {
        format!("You added it yourself. It is at {at}.")
    })
}

fn buttons(
    need: &AppNeed,
    (place, at): (&Place, usize),
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let name = &need.name;
    let service = need.service.clone().unwrap_or_default();
    let look = || {
        (
            "changed",
            "Look at what changed".to_owned(),
            Press::Connections,
        )
    };
    let main = match &need.state {
        NeedState::NotConnected(app) => {
            Some(("connect", format!("Connect {name}"), Press::Connect(app)))
        }
        NeedState::NoKnownAddress => Some(("add", "Add it yourself".to_owned(), Press::AddByHand)),
        NeedState::InTheBrowser => Some((
            "open-again",
            "Open it again".to_owned(),
            Press::SignIn(service),
        )),
        NeedState::SignIn => Some(("sign-in", "Sign in".to_owned(), Press::SignIn(service))),
        NeedState::Paused => Some(("resume", "Resume".to_owned(), Press::Resume(service))),
        NeedState::MoreFromThePerson => Some((
            "connections",
            "Open Connections".to_owned(),
            Press::Connections,
        )),
        NeedState::Failed(_) | NeedState::NothingThere => Some((
            "try-again",
            "Try again".to_owned(),
            Press::TryAgain(service),
        )),
        NeedState::Changed => Some(look()),
        NeedState::Ready if need.changed > 0 => Some(look()),
        NeedState::Connecting | NeedState::MayDoNothing | NeedState::Ready => None,
    };
    let main = main.map(|(id, label, press)| {
        // One button of a card is the loud one, and with a plan that is Build it.
        let id = place.id(id, at);
        let button = match place {
            Place::Plan(..) => design::button(id, label.clone(), cx),
            Place::Chat => design::primary_button(id, label.clone(), cx),
        };
        let (app, to) = (need.app.clone(), place.clone());
        let label = if label.contains(name.as_str()) {
            label
        } else {
            format!("{label}: {name}")
        };
        button
            .accessibility_label(label)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.app_pressed((&press, &app), &to, window, cx);
            }))
            .map(design::in_sight)
    });
    let out = match place {
        Place::Plan(plan, card) if !need.is_ready() => {
            let (plan, card, app) = (*plan, Rc::clone(card), need.app.clone());
            Some(
                design::button(place.id("leave-out", at), "Leave it out", cx)
                    .ghost()
                    .accessibility_label(format!("Leave out {name} and ask for the plan again"))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.plan_without(&card, &app, plan, window, cx);
                    }))
                    .map(design::in_sight),
            )
        }
        Place::Plan(..) | Place::Chat => None,
    };
    (main.is_some() || out.is_some()).then(|| {
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .children(main)
            .children(out)
            .into_any_element()
    })
}

/// **What may workflows do in Notion?** The answer is made of the app as it is drawn here
/// ([`McpService::let_workflows`]): what the app adds afterwards is not let in by it.
fn choices(
    need: &AppNeed,
    service: &McpService,
    (place, at): (&Place, usize),
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let name = &need.name;
    let question = parts::shown(format!("What may workflows do in {name}?"));
    let choice = |id: &str, label: &'static str, means: String, on: bool| {
        let looks = id == "look";
        let (app, shown) = (need.app.clone(), service.clone());
        v_flex()
            .id(place.id(&format!("{id}-row"), at))
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .child(
                Switch::new(place.id(id, at))
                    .checked(on)
                    .label(label)
                    .accessibility_label(parts::shown(format!("{label}. {means}")))
                    .on_click(cx.listener(move |shell, on: &bool, _, cx| {
                        let mut after = shown.clone();
                        let (look, change) = (after.workflows.look, after.workflows.change);
                        if looks {
                            after.let_workflows(*on, change);
                        } else {
                            after.let_workflows(look, *on);
                        }
                        let command = McpCommand::LetWorkflows {
                            id: after.id,
                            access: after.workflows,
                        };
                        shell.tell_connections(&app, command, cx);
                    })),
            )
            .child(parts::words(
                place.id(&format!("{id}-means"), at),
                means,
                Role::Note,
                TextRole::Caption,
                Tone::Quiet,
                cx,
            ))
            .map(design::group_in_sight)
            .into_any_element()
    };
    let look = choice("look", LOOK, format!("Read what is in {name}."), need.look);
    let change = choice(
        "change",
        CHANGE,
        format!("Add, change or take away things in {name}. It stops and waits for your yes."),
        need.change,
    );
    let hint = need.wants_change.then(|| {
        parts::words(
            place.id("hint", at),
            format!(
                "This sounds as if something is to be changed in {name}. For that, turn on \
                 \u{201c}Change things\u{201d}."
            ),
            Role::Note,
            TextRole::Body,
            Tone::Plain,
            cx,
        )
    });
    v_flex()
        .id(place.id("may", at))
        .test_support()
        .role(Role::Group)
        .aria_label(question.clone())
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .children(hint)
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(cx.theme().foreground)
                .child(question),
        )
        .child(look)
        .child(change)
        .into_any_element()
}
