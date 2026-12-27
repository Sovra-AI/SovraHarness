//! What a connected app is to workflows, on its card under Connections: what workflows
//! may do in it, which ones use it, and what stops when it is paused or removed. Also the
//! apps Sovra knows by name, which take one press to connect.
//!
//! The question itself is `workflow_panel::access`, the same as in the step editor. Which
//! workflows use an app is `workflow_panel::used_by`, read from the workflows themselves.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::Command;
use sovra_core::mcp::{KNOWN_APPS, KnownApp, McpCommand, McpService, service_id_for};
use sovra_core::workflows::connected_app_name;

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::{ModelsView, OpenWorkflow, caption};
use crate::service_connect_view::{AddMode, FULL_TEXT};
use crate::workflow_panel::access::{known_app_row, what_may_workflows_do};
use crate::workflow_panel::apps::{listed, quoted};
use crate::workflow_panel::used_by::UsedBy;

/// How many workflows a warning names before it only counts them.
const MOST_NAMED: usize = 4;

/// What is about to happen to an app that a workflow uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stops {
    Pausing,
    Removing,
}

/// What a person should know before `app` is paused or removed: the workflows that are on
/// and use it. `None` when none is.
pub(crate) fn what_stops(app: &str, uses: &[UsedBy], stops: Stops) -> Option<String> {
    let named = |kept_only: bool| -> Vec<String> {
        uses.iter()
            .filter(|one| one.on && one.kept_only == kept_only)
            .map(|one| quoted(&one.title))
            .collect()
    };
    let in_words = |mut names: Vec<String>| {
        let more = names.len().saturating_sub(MOST_NAMED);
        if more > 0 {
            names.truncate(MOST_NAMED);
            names.push(format!("{more} more"));
        }
        listed(&names)
    };
    let until = match stops {
        Stops::Pausing => format!("until you use {app} again"),
        Stops::Removing => format!("until you connect {app} again"),
    };
    let sure = named(false);
    let maybe = named(true);
    let mut said = Vec::new();
    match sure.len() {
        0 => {}
        1 => said.push(format!(
            "The workflow {} is on and uses {app}. It cannot do its steps in {app} {until}.",
            in_words(sure)
        )),
        _ => said.push(format!(
            "The workflows {} are on and use {app}. They cannot do their steps in {app} {until}.",
            in_words(sure)
        )),
    }
    match maybe.len() {
        0 => {}
        1 => said.push(format!(
            "The workflow {} is on, and the version in use may still use {app}.",
            in_words(maybe)
        )),
        _ => said.push(format!(
            "The workflows {} are on, and the versions in use may still use {app}.",
            in_words(maybe)
        )),
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// The warning, with a sign beside its words.
pub(crate) fn warning(id: SharedString, words: String, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    h_flex()
        .id(id)
        .test_support()
        .role(Role::Alert)
        .aria_label(SharedString::from(words.clone()))
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.compact)
        .child(
            Icon::new(IconName::TriangleAlert)
                .size(t.layout.icon_small)
                .flex_shrink_0()
                .text_color(cx.theme().warning),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(words),
        )
        .into_any_element()
}

fn id_of(prefix: &str, service: &str) -> SharedString {
    SharedString::from(format!("{prefix}-{service}"))
}

impl ModelsView {
    pub(crate) fn uses_of(&self, service: &str) -> &[UsedBy] {
        self.services_screen
            .uses
            .get(service)
            .map_or(&[], Vec::as_slice)
    }

    fn say_to_an_app(&mut self, command: McpCommand, cx: &mut Context<Self>) {
        self.services.notice = None;
        let _ = cx.global::<RuntimeClient>().0.send(Command::Mcp(command));
        cx.notify();
    }

    /// The apps Sovra knows the official address of, those that are not here yet.
    pub(crate) fn render_known_apps(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let rows: Vec<AnyElement> = KNOWN_APPS
            .iter()
            .filter(|app| {
                self.services
                    .service(&service_id_for(app.address))
                    .is_none()
            })
            .map(|app| known_app_row("mcp", app, Self::connect_known_app, cx))
            .collect();
        if rows.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .id("mcp-known-apps")
                .test_support()
                .role(Role::Group)
                .aria_label("Apps you can connect")
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .p(t.space.medium)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .child("Apps you can connect"),
                )
                .child(caption(
                    "Press Connect, then sign in on the app's own page in your browser. These \
                     are the addresses the makers of the apps give themselves.",
                    cx,
                ))
                .child(
                    v_flex()
                        .id("mcp-known-apps-scroll")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .max_h(t.workflow.picker_max_height)
                        .overflow_y_scroll()
                        .gap(t.space.hair)
                        .children(rows)
                        .map(|area| {
                            design::scrolls_before_its_page(
                                &self.services_screen.known_scroll,
                                area,
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    fn connect_known_app(
        &mut self,
        app: &'static KnownApp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.no_room_for(&service_id_for(app.address)) {
            self.services_screen.form_problem = Some(FULL_TEXT.to_owned());
            cx.notify();
            return;
        }
        self.services_screen.form_problem = None;
        self.services_screen.mode = AddMode::Closed;
        self.say_to_an_app(
            McpCommand::Connect {
                name: app.name.to_owned(),
                address: app.address.to_owned(),
                secret: None,
            },
            cx,
        );
    }

    /// What workflows may do in `service`, what it changed since that was said, and the
    /// workflows that use it, each opening it.
    pub(crate) fn render_for_workflows(
        &self,
        service: &McpService,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = &service.id;
        let uses = self.uses_of(id);
        let app = connected_app_name(service);
        let used_by = if uses.is_empty() {
            caption(format!("No workflow uses {app} yet."), cx)
                .id(id_of("mcp-used-by-none", id))
                .test_support()
                .into_any_element()
        } else {
            v_flex()
                .id(id_of("mcp-used-by", id))
                .test_support()
                .role(Role::List)
                .aria_label(SharedString::from(format!("Workflows that use {app}")))
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.hair)
                .child(caption(format!("Workflows that use {app}"), cx))
                .children(uses.iter().enumerate().map(|(at, one)| {
                    let workflow = one.workflow.clone();
                    let state = match (one.on, one.kept_only) {
                        (true, true) => "On. The version in use may still use it",
                        (true, false) => "On",
                        (false, _) => "Off",
                    };
                    design::button(SharedString::from(format!("mcp-used-by-{id}-{at}")), "", cx)
                        .ghost()
                        .small()
                        .h_auto()
                        .max_w_full()
                        .py(t.space.hair)
                        .accessibility_label(SharedString::from(format!(
                            "Open the workflow {}. {state}",
                            one.title
                        )))
                        .child(
                            Icon::new(IconName::Route)
                                .size(t.layout.icon_small)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .child(SharedString::from(one.title.clone())),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(state),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(OpenWorkflow(workflow.clone()));
                        }))
                        .map(design::in_sight)
                }))
                .into_any_element()
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .pt(t.space.compact)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(what_may_workflows_do(
                &format!("mcp-workflows-{id}"),
                "What may workflows do here?".to_owned(),
                service,
                Self::say_to_an_app,
                cx,
            ))
            .child(used_by)
            .into_any_element()
    }

    /// The switch of `service` was pressed. Pausing an app that a workflow is on with asks
    /// first; anything else is done at once.
    pub(crate) fn switch_service(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let app = self.services.service(id).map(connected_app_name);
        let stops = app
            .filter(|_| !on)
            .and_then(|app| what_stops(&app, self.uses_of(id), Stops::Pausing));
        self.services_screen.confirm_pause = stops.is_some().then(|| id.to_owned());
        if stops.is_none() {
            self.say_to_an_app(
                McpCommand::SetEnabled {
                    id: id.to_owned(),
                    enabled: on,
                },
                cx,
            );
        }
        cx.notify();
    }

    /// The question before an app that a workflow uses is paused.
    pub(crate) fn render_pause_question(
        &self,
        service: &McpService,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = &service.id;
        if self.services_screen.confirm_pause.as_deref() != Some(id.as_str()) || !service.enabled {
            return None;
        }
        let t = design::tokens(cx);
        let app = connected_app_name(service);
        let stops = what_stops(&app, self.uses_of(id), Stops::Pausing);
        let pauses = id.clone();
        Some(
            v_flex()
                .id(id_of("mcp-pause", id))
                .test_support()
                .role(Role::Group)
                .aria_label(SharedString::from(format!("Pause {app}?")))
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(format!("Pause {app}?")),
                )
                .children(stops.map(|words| warning(id_of("mcp-pause-stops", id), words, cx)))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::button(id_of("mcp-pause-confirm", id), "Yes, pause", cx)
                                .small()
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.services_screen.confirm_pause = None;
                                    view.say_to_an_app(
                                        McpCommand::SetEnabled {
                                            id: pauses.clone(),
                                            enabled: false,
                                        },
                                        cx,
                                    );
                                }))
                                .map(design::in_sight),
                        )
                        .child(
                            design::button(id_of("mcp-pause-keep", id), "Keep it on", cx)
                                .small()
                                .ghost()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.services_screen.confirm_pause = None;
                                    cx.notify();
                                }))
                                .map(design::in_sight),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::workflows::WorkflowId;

    use super::*;

    fn used_by(title: &str, on: bool, kept_only: bool) -> UsedBy {
        UsedBy {
            workflow: WorkflowId::new(title),
            title: title.to_owned(),
            on,
            kept_only,
        }
    }

    #[test]
    fn only_a_workflow_that_is_on_is_warned_about() {
        let off = [used_by("Notes", false, false)];
        assert_eq!(what_stops("Notion", &off, Stops::Removing), None);
        assert_eq!(what_stops("Notion", &[], Stops::Pausing), None);
        let on = [
            used_by("Notes", false, false),
            used_by("Morning", true, false),
        ];
        assert_eq!(
            what_stops("Notion", &on, Stops::Removing).as_deref(),
            Some(
                "The workflow \u{201c}Morning\u{201d} is on and uses Notion. It cannot do its \
                 steps in Notion until you connect Notion again."
            )
        );
        let both = [
            used_by("Morning", true, false),
            used_by("Evening", true, false),
            used_by("Noon", true, true),
        ];
        assert_eq!(
            what_stops("Notion", &both, Stops::Pausing).as_deref(),
            Some(
                "The workflows \u{201c}Morning\u{201d} and \u{201c}Evening\u{201d} are on and use \
                 Notion. They cannot do their steps in Notion until you use Notion again. The \
                 workflow \u{201c}Noon\u{201d} is on, and the version in use may still use Notion."
            )
        );
    }

    #[test]
    fn a_warning_names_a_few_and_counts_the_rest() {
        let many: Vec<UsedBy> = (1..=6)
            .map(|at| used_by(&format!("W{at}"), true, false))
            .collect();
        let said = what_stops("Notion", &many, Stops::Pausing).expect("they are on");
        assert!(
            said.contains("\u{201c}W4\u{201d} and 2 more are on"),
            "{said}"
        );
        assert!(!said.contains("W5"), "{said}");
    }
}
