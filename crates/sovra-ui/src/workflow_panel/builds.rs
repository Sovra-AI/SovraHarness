//! Which workflows Sovra's helper is building, and in which chat the pane shows
//! it. A build belongs to the chat its plan was approved in: there the pane
//! opens by itself, once, and stays put away when the person puts it away.

use sovra_core::workflow_builder::PlanId;
use sovra_core::workflows::WorkflowId;

/// One plan that was approved while Sovra was open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Build {
    pub(crate) plan: PlanId,
    /// The workflow, once the helper has made it.
    pub(crate) workflow: Option<WorkflowId>,
    /// The person put the pane away. It then waits for them to ask.
    closed: bool,
    /// The helper's reply is over.
    over: bool,
    /// The pane was on screen after that. From here on it is a workflow like
    /// any other, and the person opens it.
    seen: bool,
}

/// The last build of each chat.
#[derive(Debug, Default)]
pub(crate) struct Builds(Vec<(String, Build)>);

impl Builds {
    fn of(&mut self, session: &str) -> Option<&mut Build> {
        self.0
            .iter_mut()
            .find(|(chat, _)| chat == session)
            .map(|(_, build)| build)
    }

    /// The person approved `plan` in `session`.
    pub(crate) fn begin(&mut self, session: &str, plan: &PlanId) {
        self.forget(session);
        self.0.push((
            session.to_owned(),
            Build {
                plan: plan.clone(),
                workflow: None,
                closed: false,
                over: false,
                seen: false,
            },
        ));
    }

    /// The helper has made the workflow of `plan`, and is still at it when
    /// `going`. A build that is gone on with stays as the person left it.
    pub(crate) fn made(
        &mut self,
        session: &str,
        plan: &PlanId,
        workflow: &WorkflowId,
        going: bool,
    ) {
        if self.of(session).is_none_or(|build| build.plan != *plan) {
            if !going {
                // Nobody watched it: it is told by the plan's card alone.
                return;
            }
            self.begin(session, plan);
        }
        if let Some(build) = self.of(session) {
            build.workflow = Some(workflow.clone());
            build.over = !going;
            build.seen = false;
        }
    }

    /// The build the pane is to show in `session` without being asked.
    pub(crate) fn to_show(&self, session: &str) -> Option<&Build> {
        self.0
            .iter()
            .find(|(chat, _)| chat == session)
            .map(|(_, build)| build)
            .filter(|build| !(build.closed || build.over && build.seen))
    }

    /// The workflow that was built last in `session`, once there is one.
    pub(crate) fn made_in(&self, session: &str) -> Option<&WorkflowId> {
        self.0
            .iter()
            .find(|(chat, _)| chat == session)
            .and_then(|(_, build)| build.workflow.as_ref())
    }

    /// The pane shows it, on the chat that is on screen.
    pub(crate) fn shown(&mut self, session: &str) {
        if let Some(build) = self.of(session) {
            build.seen = build.over;
        }
    }

    /// The person put the pane away, or opened another workflow in its place.
    pub(crate) fn put_away(&mut self, session: &str) {
        if let Some(build) = self.of(session) {
            build.closed = true;
        }
    }

    /// **Show it being built**.
    pub(crate) fn ask_for(&mut self, session: &str, plan: &PlanId, workflow: Option<&WorkflowId>) {
        if self.of(session).is_none_or(|build| build.plan != *plan) {
            self.begin(session, plan);
        }
        if let Some(build) = self.of(session) {
            build.closed = false;
            build.seen = false;
            if build.workflow.is_none() {
                build.workflow = workflow.cloned();
            }
        }
    }

    /// Nothing is built in `session` any more.
    pub(crate) fn forget(&mut self, session: &str) {
        self.0.retain(|(chat, _)| chat != session);
    }

    /// `workflow` was deleted.
    pub(crate) fn gone(&mut self, workflow: &WorkflowId) {
        self.0
            .retain(|(_, build)| build.workflow.as_ref() != Some(workflow));
    }

    /// `plan` came to nothing: another took its place, or it was let go.
    pub(crate) fn dropped(&mut self, plan: &PlanId) {
        self.0
            .retain(|(_, build)| build.plan != *plan || build.workflow.is_some());
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(name: &str) -> PlanId {
        PlanId::new(name)
    }

    fn made(name: &str) -> WorkflowId {
        WorkflowId::from(name)
    }

    #[test]
    fn a_build_is_shown_from_the_approval_until_it_was_seen_finished() {
        let mut builds = Builds::default();
        assert_eq!(builds.to_show("chat"), None);
        builds.begin("chat", &plan("a"));
        assert_eq!(builds.to_show("chat").unwrap().workflow, None);
        assert_eq!(builds.to_show("another"), None);
        builds.shown("chat");
        builds.made("chat", &plan("a"), &made("w"), true);
        assert_eq!(
            builds.to_show("chat").unwrap().workflow,
            Some(made("w")),
            "it goes on in the same pane"
        );
        builds.made("chat", &plan("a"), &made("w"), false);
        assert!(builds.to_show("chat").is_some(), "nobody saw it finished");
        builds.shown("chat");
        assert_eq!(builds.to_show("chat"), None);
    }

    #[test]
    fn what_was_put_away_stays_away_until_it_is_asked_for() {
        let mut builds = Builds::default();
        builds.begin("chat", &plan("a"));
        builds.put_away("chat");
        assert_eq!(builds.to_show("chat"), None);
        // The next step, the end, and **Carry on** do not bring it back.
        for going in [true, false, true] {
            builds.made("chat", &plan("a"), &made("w"), going);
            assert_eq!(builds.to_show("chat"), None);
        }
        builds.ask_for("chat", &plan("a"), None);
        assert_eq!(builds.to_show("chat").unwrap().workflow, Some(made("w")));
        // Another plan is another build.
        builds.put_away("chat");
        builds.begin("chat", &plan("b"));
        assert_eq!(builds.to_show("chat").unwrap().plan, plan("b"));
    }

    #[test]
    fn a_plan_that_came_to_nothing_and_a_deleted_workflow_are_let_go() {
        let mut builds = Builds::default();
        builds.begin("one", &plan("a"));
        builds.begin("two", &plan("b"));
        builds.made("two", &plan("b"), &made("w"), true);
        builds.dropped(&plan("a"));
        builds.dropped(&plan("b"));
        assert_eq!(builds.to_show("one"), None);
        assert!(builds.to_show("two").is_some(), "its workflow is there");
        builds.gone(&made("w"));
        assert_eq!(builds.to_show("two"), None);
        // A reply that ended before this pane heard of its plan opens nothing.
        builds.made("one", &plan("c"), &made("v"), false);
        assert_eq!(builds.to_show("one"), None);
    }
}
