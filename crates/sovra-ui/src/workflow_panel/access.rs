//! **What may workflows do here?**: the two choices a person makes about a connected app,
//! and what the app changed since they made them.
//!
//! The Connections page and the step editor ask it with these same pieces, so that it
//! reads the same wherever a person meets it. What the answer means is
//! `sovra_core::mcp`'s to decide.

use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::mcp::{KnownApp, McpCommand, McpService, McpToolInfo, ToolKind, ToolStanding};
use sovra_core::workflows::{connected_action, connected_app_name, connected_tool_words};

use super::apps::{letting, letting_again, quoted};
use super::parts::shown;
use super::words::visible;
use crate::design::{self, SovraStyled as _, Surface, TextRole};

/// How a view that shows this passes on what the person said.
pub(crate) type Say<V> = fn(&mut V, McpCommand, &mut Context<V>);

/// The first letter of an app in a small tile, which tells one app from another in a
/// list. The name stands beside it, so it is not read out.
pub(crate) fn app_mark(name: &str, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let letter: String = name
        .chars()
        .find(|letter| letter.is_alphanumeric())
        .map(|letter| letter.to_uppercase().collect())
        .unwrap_or_default();
    div()
        .size(t.layout.icon_medium)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(t.radius.small)
        .border_1()
        .border_color(cx.theme().border)
        .sovra_surface(Surface::Subtle, cx)
        .sovra_text(TextRole::Caption, cx)
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .child(letter)
        .into_any_element()
}

/// The end of a control's name on screen for an app of Sovra's list.
pub(crate) fn key_of(app: &KnownApp) -> String {
    app.name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_lowercase()
}

/// An app Sovra knows and the person has not connected: its name, what it is for and
/// **Connect**. `dom` begins the names of the row and of its button.
pub(crate) fn known_app_row<V: 'static>(
    dom: &str,
    app: &'static KnownApp,
    connect: fn(&mut V, &'static KnownApp, &mut Window, &mut Context<V>),
    cx: &mut Context<V>,
) -> AnyElement {
    let t = design::tokens(cx);
    let key = key_of(app);
    h_flex()
        .id(SharedString::from(format!("{dom}-known-{key}")))
        .test_support()
        .role(Role::Group)
        .aria_label(SharedString::from(format!("{}: {}", app.name, app.about)))
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.compact)
        .py(t.space.hair)
        .child(app_mark(app.name, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().min_w_0().whitespace_normal().child(app.name))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(app.about),
                ),
        )
        .child(
            design::button(
                SharedString::from(format!("{dom}-connect-{key}")),
                "Connect",
                cx,
            )
            .accessibility_label(SharedString::from(format!("Connect {}", app.name)))
            .on_click(cx.listener(move |view, _, window, cx| connect(view, app, window, cx)))
            .map(design::in_sight),
        )
        .into_any_element()
}

/// One line of words that wraps, with a name of its own on screen.
fn note(id: impl Into<SharedString>, words: impl Into<String>, role: Role, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let words = shown(words.into());
    div()
        .id(id.into())
        .test_support()
        .role(role)
        .aria_label(words.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(words)
        .into_any_element()
}

/// One of the two choices, with a line on what it means.
fn choice<V: 'static>(
    id: &str,
    label: &'static str,
    means: String,
    on: bool,
    say: impl Fn(&mut V, bool, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let t = design::tokens(cx);
    v_flex()
        .id(SharedString::from(format!("{id}-row")))
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(
            Switch::new(SharedString::from(id.to_owned()))
                .checked(on)
                .label(label)
                .accessibility_label(SharedString::from(format!("{label}. {means}")))
                .on_click(cx.listener(move |view, checked: &bool, _, cx| {
                    say(view, *checked, cx);
                })),
        )
        .child(design::under_switch(note(
            format!("{id}-means"),
            means,
            Role::Note,
            cx,
        )))
        .map(design::group_in_sight)
        .into_any_element()
}

/// What `tool` is now, in full: a person is asked to say yes to all of it.
fn as_it_is_now(
    id: &str,
    service: &McpService,
    tool: &McpToolInfo,
    app: &str,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let (title, _) = connected_tool_words(service, tool);
    let news = match service.standing_in_workflows(&tool.name) {
        ToolStanding::New => format!("{} is new.", quoted(&title)),
        ToolStanding::Changed
        | ToolStanding::Allowed(_)
        | ToolStanding::NotAllowed(_)
        | ToolStanding::SwitchedOff
        | ToolStanding::Gone
        | ToolStanding::Paused => format!("{} is not what it was.", quoted(&title)),
    };
    let does = match ToolKind::of(tool) {
        ToolKind::Looks => format!("{app} says that it only looks things up."),
        ToolKind::Changes => "It can change things, so Sovra asks you every time.".to_owned(),
    };
    let about = tool.description.trim();
    let about = if about.is_empty() {
        format!("{app} says nothing about what it does.")
    } else {
        format!("{app} says about it now: {}", quoted(&visible(about)))
    };
    let given: Vec<String> = connected_action(service, tool)
        .map(|spec| {
            spec.inputs
                .values()
                .map(|input| input.label.clone())
                .collect()
        })
        .unwrap_or_default();
    let whole = v_flex()
        .id(SharedString::from(id.to_owned()))
        .test_support()
        .role(Role::Group)
        .aria_label(SharedString::from(news.clone()))
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .p(t.space.compact)
        .rounded(t.radius.small)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(news),
        )
        .child(note(format!("{id}-does"), does, Role::Note, cx))
        .child(note(format!("{id}-says"), about, Role::Note, cx));
    whole
        .when(!given.is_empty(), |whole| {
            whole.child(note(
                format!("{id}-given"),
                format!("A step can give it: {}.", given.join(", ")),
                Role::Note,
                cx,
            ))
        })
        .into_any_element()
}

/// What `service` changed or added since the person said what workflows may do, with
/// what it says now, and **Allow again**. `None` when there is nothing of the kind.
pub(crate) fn changed_since<V: 'static>(
    dom: &str,
    service: &McpService,
    say: Say<V>,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let again = service.to_look_at_again();
    if again.is_empty() {
        return None;
    }
    let app = connected_app_name(service);
    let access = letting_again(service);
    let id = service.id.clone();
    let lead = format!(
        "{app} changed this since you said what workflows may do. No workflow uses it until you \
         have looked."
    );
    let rows: Vec<AnyElement> = again
        .iter()
        .enumerate()
        .map(|(at, tool)| as_it_is_now(&format!("{dom}-changed-{at}"), service, tool, &app, cx))
        .collect();
    Some(
        v_flex()
            .id(SharedString::from(format!("{dom}-changed")))
            .test_support()
            .role(Role::Group)
            .aria_label(SharedString::from(format!("What {app} changed")))
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .child(note(format!("{dom}-changed-lead"), lead, Role::Note, cx))
            .children(rows)
            .child(
                design::primary_button(
                    SharedString::from(format!("{dom}-allow-again")),
                    "Allow again",
                    cx,
                )
                .accessibility_label(SharedString::from(format!(
                    "Allow again what {app} changed"
                )))
                .on_click(cx.listener(move |view, _, _, cx| {
                    say(
                        view,
                        McpCommand::LetWorkflows {
                            id: id.clone(),
                            access: access.clone(),
                        },
                        cx,
                    );
                }))
                .map(design::in_sight),
            )
            .into_any_element(),
    )
}

/// The question with its two choices, and under them what the app changed since they
/// were made. `dom` begins the name of everything in it.
pub(crate) fn what_may_workflows_do<V: 'static>(
    dom: &str,
    question: String,
    service: &McpService,
    say: Say<V>,
    cx: &mut Context<V>,
) -> AnyElement {
    let t = design::tokens(cx);
    let app = connected_app_name(service);
    let question = SharedString::from(question);
    let block = v_flex()
        .id(SharedString::from(dom.to_owned()))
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
                .sovra_text(TextRole::Body, cx)
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(question),
        );
    if service.tools.is_empty() {
        return block
            .child(note(
                format!("{dom}-later"),
                format!("You can say this once {app} is connected and Sovra knows what it can do."),
                Role::Note,
                cx,
            ))
            .into_any_element();
    }
    block
        .children(look_and_change(dom, service, say, cx))
        .children(changed_since(dom, service, say, cx))
        .into_any_element()
}

/// The two choices themselves. The answer is made of the app as it is drawn here
/// ([`McpService::let_workflows`]): what the app adds afterwards is not let in by it.
pub(crate) fn look_and_change<V: 'static>(
    dom: &str,
    service: &McpService,
    say: impl Fn(&mut V, McpCommand, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> [AnyElement; 2] {
    let app = connected_app_name(service);
    let count = |kind: ToolKind| {
        service
            .tools
            .iter()
            .filter(|tool| ToolKind::of(tool) == kind)
            .count()
    };
    let things = |count: usize| match count {
        1 => "1 thing".to_owned(),
        count => format!("{count} things"),
    };
    let looks = match count(ToolKind::Looks) {
        0 => format!("{app} has nothing that only looks things up."),
        looks => format!("Read what is in {app}. {} it can do.", things(looks)),
    };
    let changes = match count(ToolKind::Changes) {
        0 => format!("{app} has nothing that changes things."),
        changes => format!(
            "Add, change or take away things in {app}. {} it can do. A workflow stops and waits \
             for your yes each time.",
            things(changes)
        ),
    };
    let (look, change) = (service.workflows.look, service.workflows.change);
    let say_with = |service: &McpService| {
        let (service, say) = (service.clone(), say.clone());
        move |view: &mut V, look: bool, change: bool, cx: &mut Context<V>| {
            let access = letting(&service, look, change);
            say(
                view,
                McpCommand::LetWorkflows {
                    id: service.id.clone(),
                    access,
                },
                cx,
            );
        }
    };
    let (say_look, say_change) = (say_with(service), say_with(service));
    [
        choice(
            &format!("{dom}-look"),
            "Look things up",
            looks,
            look,
            move |view, on, cx| say_look(view, on, change, cx),
            cx,
        ),
        choice(
            &format!("{dom}-change"),
            "Change things (Sovra asks you every time)",
            changes,
            change,
            move |view, on, cx| say_change(view, look, on, cx),
            cx,
        ),
    ]
}
