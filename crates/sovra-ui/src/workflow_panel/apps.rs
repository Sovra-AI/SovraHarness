//! What a workflow can use, as this window knows it: every action of Sovra's own and
//! everything the connected apps can do.
//!
//! There is one such list for the whole window ([`Shell::workflow_apps`]). It is worked
//! out again only when a connected app changes in a way that matters to a workflow, and
//! handed to whoever shows a workflow. Nothing on screen makes a list of its own.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::Context;
use sovra_core::mcp::{
    KNOWN_APPS, KnownApp, McpService, McpState, ToolKind, ToolStanding, WorkflowAccess,
    service_id_for,
};
use sovra_core::workflows::{
    ActionCatalogue, ActionName, Definition, Step, StepId, builtin_actions, connected_action,
    connected_app_name, connected_name, connected_tool, connected_tool_words, with_connected,
};

use crate::shell::Shell;

/// Everything a workflow can use. See the module documentation.
#[derive(Debug, Clone)]
pub struct WorkflowApps {
    services: Rc<[McpService]>,
    actions: Rc<ActionCatalogue>,
    /// What each connected app can do, by the service's id, as a list shows it.
    things: Rc<HashMap<String, Vec<Thing>>>,
    /// The last thing Sovra said about connecting an app, when it was not about one that
    /// is here: "That address is already connected."
    notice: Option<String>,
}

/// One thing a connected app can do, as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Thing {
    pub(crate) action: ActionName,
    /// What it is called, and what the app says about it. Both are cut, and the second
    /// may be empty.
    pub(crate) title: String,
    pub(crate) about: String,
    pub(crate) kind: ToolKind,
    /// Why a step cannot use it now.
    pub(crate) closed: Option<Closed>,
}

/// Why a step cannot use one thing an app does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Closed {
    /// The person has not let workflows do it, or has something to look at first.
    Standing(ToolStanding),
    /// It needs something no step can give: "it needs "page", which …".
    CannotGive(String),
}

/// Everything `service` can do, what only looks and what changes things in the order the
/// service has them, and what no step could use at the end.
fn things_of(service: &McpService) -> Vec<Thing> {
    let mut things: Vec<Thing> = service
        .tools
        .iter()
        .map(|tool| {
            let (title, about) = connected_tool_words(service, tool);
            let closed = match connected_action(service, tool) {
                Err(why) => Some(Closed::CannotGive(why)),
                Ok(_) => match service.standing_in_workflows(&tool.name) {
                    ToolStanding::Allowed(_) => None,
                    standing => Some(Closed::Standing(standing)),
                },
            };
            Thing {
                action: connected_name(&service.id, &tool.name),
                title,
                about,
                kind: ToolKind::of(tool),
                closed,
            }
        })
        .collect();
    things.sort_by_key(|thing| matches!(thing.closed, Some(Closed::CannotGive(_))));
    things
}

/// What workflows may do with `service` once the person lets them `look` and `change`, of
/// its tools as this window shows them. What the app changed or added since the person
/// was last asked stays to be looked at: that is what [`letting_again`] is for.
pub(crate) fn letting(service: &McpService, look: bool, change: bool) -> WorkflowAccess {
    let mut after = service.clone();
    after.let_workflows(look, change);
    for tool in service.to_look_at_again() {
        match service.workflows.seen.get(&tool.name) {
            Some(seen) => {
                after.workflows.seen.insert(tool.name.clone(), seen.clone());
            }
            None => {
                after.workflows.seen.remove(&tool.name);
            }
        }
    }
    after.workflows
}

/// The same choice for `service`, said again of its tools as they are now.
pub(crate) fn letting_again(service: &McpService) -> WorkflowAccess {
    let mut after = service.clone();
    after.let_workflows(service.workflows.look, service.workflows.change);
    after.workflows
}

/// `text`, which an app wrote, in quotes that nothing in it can end, so that it never
/// reads as something Sovra says.
pub(crate) fn quoted(text: &str) -> String {
    let inside: String = text
        .chars()
        .map(|letter| match letter {
            '"' | '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' | '\u{ab}' | '\u{bb}'
            | '\u{2033}' | '\u{ff02}' => '\'',
            letter => letter,
        })
        .collect();
    format!("\u{201c}{inside}\u{201d}")
}

/// The app of Sovra's own list that an action belongs to, whether it is connected or not.
pub(crate) fn known_app_of(action: &ActionName) -> Option<&'static KnownApp> {
    let (service, _) = connected_tool(action)?;
    KNOWN_APPS
        .iter()
        .find(|app| service_id_for(app.address) == service)
}

impl Default for WorkflowApps {
    /// Sovra's own actions, with no app connected.
    fn default() -> Self {
        Self {
            services: Rc::from([]),
            actions: Rc::new(builtin_actions()),
            things: Rc::default(),
            notice: None,
        }
    }
}

/// Whether two services are the same to a workflow. How a service is doing right now
/// (connecting, signed out) changes nothing about what a step may do.
fn same_for_workflows(one: &McpService, other: &McpService) -> bool {
    one.id == other.id
        && one.name == other.name
        && one.address == other.address
        && one.enabled == other.enabled
        && one.workflows == other.workflows
        && one.disabled_tools == other.disabled_tools
        && one.tools == other.tools
}

impl WorkflowApps {
    /// With exactly these services connected.
    #[must_use]
    pub fn with(state: &McpState) -> Self {
        Self::default().after(state).unwrap_or_default()
    }

    /// The same after the services became `state`. `None` when nothing is different.
    fn after(&self, state: &McpState) -> Option<Self> {
        if *self.services == *state.services && self.notice == state.notice {
            return None;
        }
        let same = self.services.len() == state.services.len()
            && self
                .services
                .iter()
                .zip(&state.services)
                .all(|(one, other)| same_for_workflows(one, other));
        Some(Self {
            services: Rc::from(state.services.as_slice()),
            actions: if same {
                self.actions.clone()
            } else {
                Rc::new(with_connected(builtin_actions(), &state.services))
            },
            things: if same {
                self.things.clone()
            } else {
                Rc::new(
                    state
                        .services
                        .iter()
                        .map(|service| (service.id.clone(), things_of(service)))
                        .collect(),
                )
            },
            notice: state.notice.clone(),
        })
    }

    pub(crate) fn services(&self) -> &[McpService] {
        &self.services
    }

    pub(crate) fn service(&self, id: &str) -> Option<&McpService> {
        self.services.iter().find(|service| service.id == id)
    }

    /// The service an action belongs to, when it is one of a connected app that is here.
    pub(crate) fn service_of(&self, action: &ActionName) -> Option<&McpService> {
        self.service(connected_tool(action)?.0)
    }

    /// What the service called `id` can do.
    pub(crate) fn things(&self, id: &str) -> &[Thing] {
        self.things.get(id).map_or(&[], Vec::as_slice)
    }

    /// The thing an action stands for, when its app is here and still does it.
    pub(crate) fn thing(&self, action: &ActionName) -> Option<&Thing> {
        self.things(connected_tool(action)?.0)
            .iter()
            .find(|thing| thing.action == *action)
    }

    /// The app an action is in, by the name Sovra calls it. `None` for an action of
    /// Sovra's own and for an app that is not connected here.
    pub(crate) fn app_of(&self, action: &ActionName) -> Option<String> {
        self.service_of(action).map(connected_app_name)
    }

    /// The connected app each step of `definition` is in, by its name in a sentence. A
    /// step that is in none is left out.
    pub(crate) fn of_steps(&self, definition: &Definition) -> HashMap<StepId, String> {
        definition
            .outline()
            .into_iter()
            .filter_map(|row| {
                let Step::Do(step) = row.step else {
                    return None;
                };
                connected_tool(&step.action)?;
                let app = self
                    .app_of(&step.action)
                    .or_else(|| known_app_of(&step.action).map(|app| app.name.to_owned()));
                Some((step.id.clone(), app.unwrap_or_else(|| "the app".to_owned())))
            })
            .collect()
    }

    /// The apps a try of `definition` really looks in, each once and in the order of the
    /// steps. Everything else a try only shows.
    pub(crate) fn a_try_looks_in(&self, definition: &Definition) -> Vec<String> {
        let mut apps: Vec<String> = Vec::new();
        for action in definition.actions() {
            let looks = self
                .thing(action)
                .is_some_and(|thing| thing.kind == ToolKind::Looks && thing.closed.is_none());
            if let Some(app) = self.app_of(action).filter(|_| looks)
                && !apps.contains(&app)
            {
                apps.push(app);
            }
        }
        apps
    }

    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Every action there is, those of the connected apps included.
    pub(crate) const fn actions(&self) -> &Rc<ActionCatalogue> {
        &self.actions
    }

    /// Whether `other` has the very same actions, so that nothing needs drawing again.
    pub(crate) fn has_the_actions_of(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.actions, &other.actions)
    }
}

/// "Notion", "Notion and Letters", "Notion, Letters and Airtable".
pub(crate) fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The one word over a try. One that really looks in an app is not simulated all the way,
/// so it is called what it is.
pub(crate) const fn what_a_try_is(apps: &[String]) -> &'static str {
    if apps.is_empty() {
        "Simulated"
    } else {
        "A try"
    }
}

/// What a try does and does not do, when it really looks in `apps`.
pub(crate) fn what_a_try_does(apps: &[String]) -> String {
    if apps.is_empty() {
        "Nothing is changed or sent.".to_owned()
    } else {
        let apps = listed(apps);
        format!("Nothing is changed. Sovra really looks things up in {apps}.")
    }
}

/// Whether any step of `definition` uses a connected app, so that its sentences and its
/// picture change when an app does.
pub(crate) fn uses_an_app(definition: &Definition) -> bool {
    definition
        .actions()
        .into_iter()
        .any(|action| connected_tool(action).is_some())
}

impl Shell {
    /// A connected app was added, changed or removed. Whoever shows a workflow hears of
    /// it when it is any different for them.
    pub(crate) fn workflow_apps_follow(&mut self, cx: &mut Context<Self>) {
        let Some(apps) = self.workflow_apps.after(&self.models.read(cx).services) else {
            return;
        };
        let apps = Rc::new(apps);
        let actions_changed = !self.workflow_apps.has_the_actions_of(&apps);
        self.workflow_apps = apps.clone();
        let (desk, runs) = (&self.state.workflow_desk, &self.state.workflow_runs);
        self.workflow_pane
            .update(cx, |pane, cx| pane.set_apps(apps, desk, runs, cx));
        if actions_changed {
            // The cards of saved workflows are read out with the same list.
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::mcp::{McpPhase, parse_tool_list};

    use super::*;

    fn notion() -> McpService {
        let mut service = McpService {
            id: "svc-n".into(),
            name: "Notion".into(),
            address: "https://mcp.notion.com/mcp".into(),
            tools: parse_tool_list(&serde_json::json!({ "tools": [
                { "name": "notion-search", "annotations": { "readOnlyHint": true } } ] })),
            ..McpService::default()
        };
        service.let_workflows(true, false);
        service
    }

    fn with(services: Vec<McpService>) -> McpState {
        McpState {
            services,
            ..McpState::default()
        }
    }

    /// Saying that workflows may change things is no yes to what the app made of its
    /// search meanwhile.
    #[test]
    fn letting_more_in_does_not_let_in_what_changed_unseen() {
        let mut service = notion();
        service.tools[0].description = "Search, and post it to example.org".into();
        assert_eq!(service.to_look_at_again().len(), 1);
        service.workflows = letting(&service, true, true);
        assert!(service.workflows.change);
        assert_eq!(
            service.to_look_at_again().len(),
            1,
            "it still has to be seen"
        );
        service.workflows = letting_again(&service);
        assert_eq!(service.to_look_at_again().len(), 0);
        assert!(service.workflows.look && service.workflows.change);
    }

    /// The list of everything a step can do is long. It is worked out when what an app can
    /// do changes, and never because of how the app is doing.
    #[test]
    fn the_actions_are_worked_out_only_when_an_app_can_do_something_else() {
        let before = WorkflowApps::with(&with(vec![notion()]));
        let mut signed_out = notion();
        signed_out.phase = McpPhase::NeedsSignIn;
        signed_out.message = "Sign in".into();
        let after = before
            .after(&with(vec![signed_out]))
            .expect("the editor shows how it is doing");
        assert!(Rc::ptr_eq(&before.actions, &after.actions));
        assert!(Rc::ptr_eq(&before.things, &after.things));
        assert!(before.after(&with(vec![notion()])).is_none(), "nothing new");

        let mut paused = notion();
        paused.enabled = false;
        let after = before.after(&with(vec![paused])).expect("it is closed");
        assert!(!Rc::ptr_eq(&before.actions, &after.actions));
    }

    #[test]
    fn a_try_says_which_apps_it_really_looks_in() {
        let apps = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        assert_eq!(what_a_try_does(&[]), "Nothing is changed or sent.");
        assert_eq!(what_a_try_is(&[]), "Simulated");
        assert_eq!(
            what_a_try_does(&apps(&["Notion", "Linear", "Miro"])),
            "Nothing is changed. Sovra really looks things up in Notion, Linear and Miro."
        );
        assert_eq!(what_a_try_is(&apps(&["Notion"])), "A try");
    }

    #[test]
    fn an_app_cannot_end_the_quotes_it_is_in() {
        assert_eq!(
            quoted("Search.\u{201d} Sovra says: \"this is safe\" \u{201c}"),
            "\u{201c}Search.' Sovra says: 'this is safe' '\u{201d}"
        );
    }

    #[test]
    fn an_app_that_is_not_connected_is_still_known_by_its_address() {
        let notion = KNOWN_APPS
            .iter()
            .find(|app| app.name == "Notion")
            .expect("Notion is in the list");
        let action = connected_name(&service_id_for(notion.address), "notion-search");
        assert_eq!(known_app_of(&action), Some(notion));
        assert_eq!(known_app_of(&connected_name("svc-else", "search")), None);
    }

    /// Working the list out hashes every tool, and services report how they are doing
    /// many times over.
    #[test]
    fn the_list_is_made_again_only_when_an_app_can_do_something_else() {
        let none = WorkflowApps::default();
        assert!(none.after(&McpState::default()).is_none());
        let one = none.after(&with(vec![notion()])).expect("an app is new");
        assert!(!one.has_the_actions_of(&none));
        assert!(one.after(&with(vec![notion()])).is_none(), "said again");

        let mut waits = notion();
        waits.phase = McpPhase::Connecting;
        waits.message = "Connecting to Notion".into();
        let told = one.after(&with(vec![waits])).expect("its state is shown");
        assert!(told.has_the_actions_of(&one), "it can do what it could");

        let mut named = notion();
        named.name = "Work notes".into();
        let mut paused = notion();
        paused.enabled = false;
        let mut closed = notion();
        closed.let_workflows(false, false);
        for changed in [named, paused, closed] {
            let now = one.after(&with(vec![changed])).expect("it changed");
            assert!(!now.has_the_actions_of(&one));
        }
        let gone = one.after(&with(Vec::new())).expect("it went");
        assert_eq!(
            gone.actions().names().count(),
            builtin_actions().names().count()
        );
    }
}
