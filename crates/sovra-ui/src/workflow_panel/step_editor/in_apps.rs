//! **In another app**: what a step can do in the apps a person connected, and
//! connecting one more without leaving the step.
//!
//! It is the second half of the list a step's action is chosen from (`parts.rs`). Each
//! app is a line with its name; opened, it shows what it can do, those that only look
//! first and those that change things after them. What a step may not use is shown as
//! well, closed, with the reason and the way to allow it. Whether something may be used
//! is `McpService::standing_in_workflows`'s to say, and never decided here.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::mcp::{
    ConnectFailure, KNOWN_APPS, KnownApp, McpCommand, McpPhase, McpService, ToolKind, ToolStanding,
    service_id_for,
};
use sovra_core::workflows::{ActionName, FindingKind, Step, connected_app_name, connected_tool};

use super::super::access::{app_mark, changed_since, known_app_row, what_may_workflows_do};
use super::super::apps::{Closed, Thing, known_app_of, letting, quoted};
use super::super::fixes::{asks_the_app, let_in, let_words};
use super::super::parts::shown;
use super::super::step_words::{NewStep, wrapping_button};
use super::{StepEditor, StepEditorEvent, shortened_to};
use crate::design::{self, SovraStyled as _, Surface, TextRole};

/// The most things of one app that are listed at once. The rest are found by typing.
const MOST_LISTED: usize = 60;
/// How much of what an app says about one thing a list shows.
const MOST_SAID: usize = 120;

/// Where the person is in **In another app**.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Connecting {
    /// The apps that can be connected are listed.
    Choosing,
    /// This one is being connected, or was just now and the person has not gone on.
    To(&'static KnownApp),
}

/// Which app's list is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AppOpen {
    /// The only one there is, until the person opens or closes one.
    Untouched,
    Closed,
    /// By the service's id.
    One(String),
}

/// What a person has opened among the things a step can do in another app.
pub(super) struct InOther {
    pub(super) open: AppOpen,
    /// The app in which it is asked what workflows may do.
    access: Option<String>,
    /// Whether the apps to connect are listed, or one is on its way.
    pub(super) connecting: Option<Connecting>,
    /// The app on its way was not here before the person connected it from this list.
    joined_here: bool,
    /// Everything an app's step can be given besides what it needs is on screen.
    pub(super) more_inputs: bool,
    /// The keyboard waits here while what it was on makes way for another part.
    pub(super) focus: FocusHandle,
    scroll: ScrollHandle,
    known_scroll: ScrollHandle,
}

impl InOther {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            open: AppOpen::Untouched,
            access: None,
            connecting: None,
            joined_here: false,
            more_inputs: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            known_scroll: ScrollHandle::new(),
        }
    }

    /// The list is as it is when it is first opened.
    pub(super) fn close(&mut self) {
        self.open = AppOpen::Untouched;
        self.access = None;
        self.connecting = None;
        self.joined_here = false;
    }
}

/// How one app stands in the list: how it is doing, in words, and what can be pressed to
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
            words: format!("Connecting to {app}…"),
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

fn heading(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .pt(t.space.compact)
        .sovra_text(TextRole::Caption, cx)
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(t.text_secondary)
        .child(words.into())
        .into_any_element()
}

/// One thing to pick, as every row of the list looks: an icon, what it is called, and a
/// line about it.
pub(super) fn pick_row(id: String, icon: IconName, title: &str, about: &str, cx: &App) -> Button {
    let t = design::tokens(cx);
    let said = if about.is_empty() {
        title.to_owned()
    } else {
        format!("{title}. {about}")
    };
    design::button(SharedString::from(id), "", cx)
        .ghost()
        .w_full()
        .h_auto()
        .justify_start()
        .py(t.space.compact)
        .icon(icon)
        .accessibility_label(shown(said))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(shown(title.to_owned())),
                )
                .when(!about.is_empty(), |row| {
                    row.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(shown(about.to_owned())),
                    )
                }),
        )
}

impl StepEditor {
    /// The apps a person can still connect: those of Sovra's own list that are not here.
    fn not_here(&self) -> impl Iterator<Item = &'static KnownApp> + '_ {
        KNOWN_APPS.iter().filter(|app| {
            let id = service_id_for(app.address);
            self.apps.service(&id).is_none()
        })
    }

    /// The app whose list is open: the one the person opened, and the only one there is
    /// until they close it.
    fn open_app(&self) -> Option<&str> {
        match (&self.in_other.open, self.apps.services()) {
            (AppOpen::One(id), _) => Some(id),
            (AppOpen::Untouched, [only]) => Some(&only.id),
            (AppOpen::Untouched | AppOpen::Closed, _) => None,
        }
    }

    /// Asks something of a connected app: the page that owns the editor passes it on.
    #[expect(
        clippy::unused_self,
        reason = "it is how this view says something to an app, as `Say` has every view do"
    )]
    pub(super) fn ask_app(&mut self, command: McpCommand, cx: &mut Context<Self>) {
        cx.emit(StepEditorEvent::AskApp(command));
        cx.notify();
    }

    /// Connects `app` and follows it here, in the list the step's action is chosen from.
    pub(in super::super) fn connect(&mut self, app: &'static KnownApp, cx: &mut Context<Self>) {
        self.choosing_action = self.step_id().is_some();
        self.in_other.connecting = Some(Connecting::To(app));
        let id = service_id_for(app.address);
        self.in_other.joined_here = self.apps.service(&id).is_none();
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

    fn connect_pressed(
        &mut self,
        app: &'static KnownApp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The button goes with its list, and the keyboard stays here.
        self.in_other.focus.focus(window, cx);
        self.connect(app, cx);
    }

    /// The person is done with an app they connected here: its list is open to pick from,
    /// and a step that was only waiting for the app is there again as it was.
    fn connected_now(&mut self, app: &KnownApp, cx: &mut Context<Self>) {
        self.in_other.connecting = None;
        let id = service_id_for(app.address);
        let waited = self.own_app() == Some(id.as_str());
        self.choosing_action = !waited && self.step_id().is_some();
        self.in_other.open = AppOpen::One(id);
        cx.notify();
    }

    /// Whether the step shown is in a connected app, or in one that was.
    pub(super) fn is_in_an_app(&self) -> bool {
        self.own_app().is_some()
    }

    /// The service the step shown is in, by its id.
    fn own_app(&self) -> Option<&str> {
        let Step::Do(step) = self.definition.find(self.step_id()?)? else {
            return None;
        };
        Some(connected_tool(&step.action)?.0)
    }

    /// **In another app**, for the list of what a step can do. `looked_for` is what was
    /// typed over that list, in small letters. `None` when nothing here matches it.
    pub(super) fn in_apps(
        &mut self,
        looked_for: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let block = v_flex()
            .id("workflow-step-apps")
            .test_support()
            .track_focus(&self.in_other.focus)
            .role(Role::Group)
            .aria_label("In another app")
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .pt(t.space.compact)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(Self::label("In another app", cx));
        if let Some(Connecting::To(app)) = self.in_other.connecting {
            return Some(block.child(self.joining(app, cx)).into_any_element());
        }
        let apps = self.apps.clone();
        let searching = !looked_for.trim().is_empty();
        let mut rows: Vec<AnyElement> = Vec::new();
        for service in apps.services() {
            let app = connected_app_name(service);
            let of_this_name = matches(looked_for, &[&app]);
            let things: Vec<&Thing> = apps
                .things(&service.id)
                .iter()
                .filter(|thing| {
                    of_this_name || matches(looked_for, &[&thing.title, &thing.about, &app])
                })
                .collect();
            if searching && things.is_empty() && !of_this_name {
                continue;
            }
            let open = searching || self.open_app() == Some(service.id.as_str());
            rows.push(Self::app_line(service, &app, open, cx));
            if open {
                rows.push(self.what_it_can_do(service, &app, &things, cx));
            }
        }
        let others: Vec<&'static KnownApp> = self
            .not_here()
            .filter(|app| matches(looked_for, &[app.name, app.about]))
            .collect();
        let none_here = apps.services().is_empty();
        if searching && rows.is_empty() && others.is_empty() {
            return None;
        }
        let listed = !rows.is_empty();
        let block = block
            .when(none_here && !searching, |block| {
                block.child(Self::help(
                    "workflow-step-apps-none".to_owned(),
                    "A step can also look things up and change things in the apps you use, such \
                     as Notion. Connect one first.",
                    cx,
                ))
            })
            .when(listed, |block| {
                block.child(
                    v_flex()
                        .id("workflow-step-apps-scroll")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .max_h(t.workflow.picker_max_height)
                        .overflow_y_scroll()
                        .gap(t.space.hair)
                        .children(rows)
                        .map(|area| design::scrolls_before_its_page(&self.in_other.scroll, area)),
                )
            });
        let choosing = self.in_other.connecting == Some(Connecting::Choosing);
        let block = block.when(!searching, |block| {
            block.child(
                h_flex().w_full().min_w_0().flex_wrap().child(
                    wrapping_button(
                        "workflow-step-connect-app",
                        if choosing {
                            IconName::ChevronDown
                        } else {
                            IconName::Plus
                        },
                        if none_here {
                            "Connect an app"
                        } else {
                            "Connect another app"
                        },
                        cx,
                    )
                    .toggled(choosing)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.in_other.connecting = match this.in_other.connecting {
                            Some(Connecting::Choosing) => None,
                            Some(Connecting::To(_)) | None => Some(Connecting::Choosing),
                        };
                        cx.notify();
                    }))
                    .map(design::in_sight),
                ),
            )
        });
        let block = if (choosing || searching) && !others.is_empty() {
            block.child(self.apps_to_connect(&others, cx))
        } else {
            block
        };
        Some(
            block
                .when(choosing && !searching, |block| {
                    block.child(Self::somewhere_else(cx))
                })
                .into_any_element(),
        )
    }

    /// The line of one connected app, which opens what it can do.
    fn app_line(service: &McpService, app: &str, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let state = match doing(service, app) {
            Some(_) if !service.enabled => "Paused".to_owned(),
            Some(_) => service.phase.label().to_owned(),
            None => match service.tools.len() {
                0 => "Nothing a step can do".to_owned(),
                1 => "1 thing it can do".to_owned(),
                count => format!("{count} things it can do"),
            },
        };
        let id = service.id.clone();
        design::button(
            SharedString::from(format!("workflow-step-app-{}", service.id)),
            "",
            cx,
        )
        .ghost()
        .w_full()
        .h_auto()
        .justify_start()
        .py(t.space.compact)
        .toggled(open)
        .accessibility_label(SharedString::from(format!("{app}. {state}")))
        .child(app_mark(app, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(SharedString::from(app.to_owned())),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(state),
                ),
        )
        .child(
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(t.layout.icon_small)
            .flex_shrink_0(),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.in_other.open = if open {
                AppOpen::Closed
            } else {
                AppOpen::One(id.clone())
            };
            this.in_other.access = None;
            cx.notify();
        }))
        .map(design::in_sight)
        .into_any_element()
    }

    /// Everything one app can do, those that look before those that change things.
    fn what_it_can_do(
        &self,
        service: &McpService,
        app: &str,
        things: &[&Thing],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let dom = format!("workflow-step-app-{}", service.id);
        let asked = self.in_other.access.as_deref() == Some(service.id.as_str());
        let toggles = service.id.clone();
        let mut block = v_flex()
            .id(SharedString::from(format!("{dom}-things")))
            .test_support()
            .role(Role::Group)
            .aria_label(SharedString::from(format!("What {app} can do")))
            .w_full()
            .min_w_0()
            .pl(t.space.medium)
            .gap(t.space.hair)
            .children(Self::how_it_is_doing(&dom, service, app, cx));
        if service.tools.is_empty() {
            return block
                .when(service.phase == McpPhase::Connected, |block| {
                    block.child(Self::help(
                        format!("{dom}-nothing"),
                        &format!("{app} is connected, and offers nothing a step can do."),
                        cx,
                    ))
                })
                .into_any_element();
        }
        block = block.child(
            h_flex().w_full().min_w_0().flex_wrap().child(
                wrapping_button(
                    SharedString::from(format!("{dom}-may")),
                    if asked {
                        IconName::ChevronDown
                    } else {
                        IconName::Settings
                    },
                    format!("What may workflows do in {app}?"),
                    cx,
                )
                .toggled(asked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.in_other.access = (!asked).then(|| toggles.clone());
                    cx.notify();
                }))
                .map(design::in_sight),
            ),
        );
        if asked {
            block = block.child(
                div()
                    .w_full()
                    .min_w_0()
                    .p(t.space.small)
                    .rounded(t.radius.small)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(what_may_workflows_do(
                        &format!("{dom}-access"),
                        format!("What may workflows do in {app}?"),
                        service,
                        Self::ask_app,
                        cx,
                    )),
            );
        }
        let left_out = things.len().saturating_sub(MOST_LISTED);
        let mut room = MOST_LISTED;
        for kind in [ToolKind::Looks, ToolKind::Changes] {
            let of_kind: Vec<&&Thing> = things
                .iter()
                .filter(|thing| thing.kind == kind)
                .take(room)
                .collect();
            room -= of_kind.len();
            if of_kind.is_empty() {
                continue;
            }
            block = block.child(heading(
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
                block = block.child(Self::let_them(&dom, service, app, kind, cx));
            }
            for thing in of_kind {
                block = block.child(match &thing.closed {
                    None => Self::open_thing(thing, cx),
                    Some(closed) => Self::closed_thing(thing, closed, service, app, cx),
                });
            }
        }
        if left_out > 0 {
            block = block.child(Self::help(
                format!("{dom}-more"),
                &format!("There are {left_out} more. Type a word above to find one."),
                cx,
            ));
        }
        block.into_any_element()
    }

    /// How an app that is not simply connected is doing, with what gets on with it.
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
                .gap(t.space.hair)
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ask_app(command.clone(), cx);
                        }))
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
                wrapping_button(
                    SharedString::from(format!("{dom}-{key}")),
                    IconName::LockOpen,
                    let_words(kind, app),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.ask_app(
                        McpCommand::LetWorkflows {
                            id: id.clone(),
                            access: access.clone(),
                        },
                        cx,
                    );
                }))
                .map(design::in_sight),
            )
            .into_any_element()
    }

    /// The line under something an app does: when Sovra asks, and what the app says.
    fn about_line(thing: &Thing) -> String {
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

    fn open_thing(thing: &Thing, cx: &mut Context<Self>) -> AnyElement {
        let picked = NewStep::Do(thing.action.clone());
        pick_row(
            format!("workflow-step-action-{}", thing.action),
            match thing.kind {
                ToolKind::Looks => IconName::Search,
                ToolKind::Changes => IconName::PenLine,
            },
            &thing.title,
            &Self::about_line(thing),
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.kind_picked(&picked, cx)))
        .map(design::in_sight)
        .into_any_element()
    }

    /// Something no step can use now: its name, why, and the way to allow it where that
    /// is about it alone.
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
            .px(t.space.small)
            .py(t.space.compact)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.compact)
                    .text_color(t.text_secondary)
                    .child(
                        Icon::new(IconName::Lock)
                            .size(t.layout.icon_small)
                            .flex_shrink_0(),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .child(shown(thing.title.clone())),
                            )
                            .children(why.map(|why| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .sovra_text(TextRole::Caption, cx)
                                    .child(shown(why))
                            })),
                    ),
            )
            .children(look_at_it.then(|| {
                wrapping_button(
                    SharedString::from(format!("{dom}-look")),
                    IconName::Eye,
                    "Look at what changed",
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.in_other.access = Some(toggles.clone());
                    this.in_other.scroll.set_offset(gpui_kit::Point::default());
                    cx.notify();
                }))
                .map(design::in_sight)
            }))
            .children(on_again.map(|command| {
                wrapping_button(
                    SharedString::from(format!("{dom}-on")),
                    IconName::LockOpen,
                    "Switch it on again",
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.ask_app(command.clone(), cx);
                }))
                .map(design::in_sight)
            }))
            .into_any_element()
    }

    /// The apps Sovra knows and the person has not connected, each with **Connect**.
    fn apps_to_connect(&self, others: &[&'static KnownApp], cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let rows: Vec<AnyElement> = others
            .iter()
            .map(|app| known_app_row("workflow-step", app, Self::connect_pressed, cx))
            .collect();
        v_flex()
            .id("workflow-step-known-scroll")
            .test_support()
            .w_full()
            .min_w_0()
            .max_h(t.workflow.picker_max_height)
            .overflow_y_scroll()
            .gap(t.space.hair)
            .children(rows)
            .map(|area| design::scrolls_before_its_page(&self.in_other.known_scroll, area))
            .into_any_element()
    }

    /// Where an app that is not in Sovra's list is added.
    fn somewhere_else(cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.hair)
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
        wrapping_button(
            SharedString::from(id),
            IconName::ArrowRight,
            "Open Connections",
            cx,
        )
        .on_click(cx.listener(|_, _, _, cx| cx.emit(StepEditorEvent::OpenConnections)))
        .map(design::in_sight)
        .into_any_element()
    }

    /// An app on its way: what Sovra does, what the person has to do, and once it is
    /// there, what workflows may do in it.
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
                None => (IconName::LoaderCircle, format!("Asking {name}…")),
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
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.compact)
                    .child(app_mark(name, cx))
                    .child(div().flex_1().min_w_0().child(Self::line(
                        "workflow-step-joining-state".to_owned(),
                        icon,
                        None,
                        words,
                        Role::Status,
                        cx,
                    ))),
            )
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
                    .gap(t.space.compact)
                    .when(connected, |row| {
                        row.child(
                            design::primary_button("workflow-step-joined", "Go on", cx)
                                .accessibility_label(SharedString::from(format!(
                                    "Go on to what the step does in {name}"
                                )))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.in_other.focus.focus(window, cx);
                                    this.connected_now(app, cx);
                                }))
                                .map(design::in_sight),
                        )
                    })
                    .children(button.map(|(key, words, command)| {
                        design::button(
                            SharedString::from(format!("workflow-step-joining-{key}")),
                            words,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ask_app(command.clone(), cx);
                        }))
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
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.in_other.focus.focus(window, cx);
                                    this.in_other.connecting = Some(Connecting::Choosing);
                                    // Half a connection is of no use to anybody. One that
                                    // was here before has been used, and stays.
                                    if started && this.in_other.joined_here {
                                        this.ask_app(
                                            McpCommand::Remove {
                                                id: service_id_for(app.address),
                                            },
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                }))
                                .map(design::in_sight),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Why the app step shown cannot do its work now, with what puts it right: for a
    /// step that is there already. `None` when nothing is in its way.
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
        // The finding over the step says what is not allowed and has the button for it.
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
                    wrapping_button(
                        "workflow-step-does-on",
                        IconName::LockOpen,
                        "Switch it on again",
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ask_app(command.clone(), cx);
                    }))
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

    /// What a step in a connected app does, as two things to press: which app, and what it
    /// does there. Each opens the list to choose another from.
    pub(super) fn where_and_what(
        &self,
        action: &ActionName,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let thing = self.apps.thing(action);
        let app = self
            .apps
            .app_of(action)
            .or_else(|| known_app_of(action).map(|app| app.name.to_owned()));
        let what = thing.map(|thing| thing.title.clone());
        let picker = |id: &'static str,
                      over: &str,
                      words: String,
                      mark: Option<AnyElement>,
                      cx: &mut Context<Self>| {
            let other_app = id == "workflow-step-which-app";
            v_flex()
                .min_w_0()
                .items_start()
                .gap(t.space.hair)
                .child(Self::label(over, cx))
                .child(
                    design::button(id, "", cx)
                        .h_auto()
                        .max_w_full()
                        .py(t.space.compact)
                        .accessibility_label(SharedString::from(format!(
                            "{over}: {words}. Choose another"
                        )))
                        .children(mark)
                        .child(div().min_w_0().whitespace_normal().child(shown(words)))
                        .child(
                            Icon::new(IconName::ChevronDown)
                                .size(t.layout.icon_small)
                                .flex_shrink_0(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.choosing_action {
                                this.close_the_list();
                            } else {
                                this.choose_what_it_does(other_app);
                            }
                            cx.notify();
                        }))
                        .map(design::in_sight),
                )
                .into_any_element()
        };
        let mark = app.as_deref().map(|app| app_mark(app, cx));
        let name = app
            .clone()
            .unwrap_or_else(|| "An app that is not connected here".to_owned());
        let mut parts = vec![
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_start()
                .gap(t.space.medium)
                .child(picker(
                    "workflow-step-which-app",
                    "Which app",
                    name.clone(),
                    mark,
                    cx,
                ))
                .child(picker(
                    "workflow-step-change-action",
                    "What it does",
                    what.unwrap_or_else(|| "Nothing yet".to_owned()),
                    None,
                    cx,
                ))
                .into_any_element(),
        ];
        let help = match (thing, self.apps.service_of(action)) {
            (Some(thing), _) if thing.about.is_empty() => None,
            (Some(thing), _) => Some(format!("{name} says: {}", quoted(&thing.about))),
            (None, Some(_)) => Some(format!(
                "{name} does not offer what this step did any more. Choose something else."
            )),
            (None, None) if app.is_some() => Some(format!(
                "{name} is not connected here, so this step cannot do its work. Connect it, or \
                 choose something else."
            )),
            (None, None) => Some(
                "The app this step uses is not connected here. Connect it under Connections, or \
                 choose something else."
                    .to_owned(),
            ),
        };
        parts.extend(help.map(|help| Self::help("workflow-step-does-help".to_owned(), &help, cx)));
        parts
    }

    /// Opens the list of what a step can do on the app the step shown is in, or with
    /// every app closed so that another can be chosen.
    pub(super) fn choose_what_it_does(&mut self, other_app: bool) {
        let own = self.own_app().map(str::to_owned);
        self.close_the_list();
        self.choosing_action = true;
        self.in_other.open = match own {
            Some(_) if other_app => AppOpen::Closed,
            Some(own) => AppOpen::One(own),
            None => AppOpen::Untouched,
        };
    }
}
