//! Search by meaning: whether a helper finds saved details by what they mean,
//! and which helper that is. What it sends where is said before it is chosen.

use super::*;
use sovra_core::{MemorySearchHelper, MemorySemanticPhase};

/// How many helpers are offered at once.
const MOST_HELPERS: usize = 20;

impl MemoryView {
    fn search_helper(&self) -> Option<&MemorySearchHelper> {
        self.changes
            .semantic
            .state
            .setting
            .as_ref()
            .map(|setting| &setting.target)
    }

    /// What its line on the page says.
    pub(super) fn meaning_words(&self) -> (String, State) {
        match &self.changes.semantic.phase {
            MemorySemanticPhase::Disabled => ("Off".into(), State::Fine),
            MemorySemanticPhase::Paused => ("Paused".into(), State::Fine),
            MemorySemanticPhase::Updating => ("Getting ready…".into(), State::Fine),
            MemorySemanticPhase::Ready => ("On".into(), State::Fine),
            MemorySemanticPhase::Failed(_) => ("Not working".into(), State::Failed),
        }
    }

    pub(super) fn semantic_controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let busy = self.changes.loading;
        let mut panel = v_flex()
            .id("memory-semantic")
            .test_support()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.medium)
            .child(parts::caption(
                "memory-semantic-what",
                "In a chat, Sovra looks up the details that fit. With this it also finds those that say the same in other words: “tea” finds “jasmine with breakfast”.",
                cx,
            ))
            .child(match &self.changes.semantic.phase {
                MemorySemanticPhase::Failed(reason) => parts::problem(
                    "memory-semantic-status",
                    format!(
                        "Search by meaning is not working. {} Sovra still finds the same words.",
                        plain_reason(reason)
                    ),
                    None,
                    cx,
                ),
                phase => Self::status_line(
                    "memory-semantic-status",
                    match phase {
                        MemorySemanticPhase::Disabled => {
                            "It is off. Sovra still finds the same words."
                        }
                        MemorySemanticPhase::Paused => {
                            "It is paused, because remembering is off."
                        }
                        MemorySemanticPhase::Updating => "It is getting your details ready…",
                        MemorySemanticPhase::Ready | MemorySemanticPhase::Failed(_) => {
                            "It is on."
                        }
                    },
                    cx,
                ),
            })
            .children(self.said_at(Spot::Meaning, cx));
        if let Some(helper) = self.search_helper() {
            let turn_off = design::resting(
                design::calm_button("memory-disable-semantic", "Turn it off", cx)
                    .accessibility_label("Turn off search by meaning")
                    .self_start(),
                busy,
                cx,
            )
            .on_click(cx.listener(|view, _, _, cx| {
                view.change(MemoryAction::ConfigureSemantic(None), cx);
            }));
            panel = match helper {
                MemorySearchHelper::BuiltIn { .. } => {
                    panel.child(crate::widgets::model_destination::built_in_choice(
                        "memory-current-destination".into(),
                        turn_off,
                        cx,
                    ))
                }
                MemorySearchHelper::Service(target) => {
                    panel.child(crate::widgets::model_destination::choice(
                        target,
                        "memory-current-destination".into(),
                        turn_off,
                        cx,
                    ))
                }
            };
        }
        if self.choosing {
            return panel.child(self.helper_choice(cx));
        }
        let choose = if self.search_helper().is_some() {
            design::calm_button("memory-choose-semantic", "Choose another helper", cx)
        } else {
            design::action_button("memory-choose-semantic", "Choose a search helper", cx)
        };
        panel.child(design::in_sight(
            design::resting(choose, busy, cx).on_click(cx.listener(|view, _, _, cx| {
                view.choosing = true;
                cx.notify();
            })),
        ))
    }

    fn use_helper(&mut self, helper: MemorySearchHelper, cx: &mut Context<Self>) {
        self.choosing = false;
        self.change(MemoryAction::ConfigureSemantic(Some(helper)), cx);
    }

    fn helper_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let busy = self.changes.loading;
        let candidates = sovra_core::file_index::semantic::embedding_targets(
            &self.models.read(cx).state,
            self.embedding_search.read(cx).value().as_ref(),
        );
        let mut chooser = v_flex()
            .id("memory-semantic-chooser")
            .test_support()
            .role(Role::Group)
            .aria_label("Choose a search helper")
            .w_full()
            .min_w_0()
            .gap(t.space.medium);
        // The helper this copy of Sovra carries comes first: it is the one
        // choice that sends nothing. It is not offered again while in use.
        if let Some(model) = self.changes.semantic.built_in.clone()
            && !self
                .search_helper()
                .is_some_and(MemorySearchHelper::is_built_in)
        {
            chooser = chooser.child(crate::widgets::model_destination::built_in_choice(
                "memory-semantic-built-in".into(),
                design::resting(
                    design::action_button("memory-enable-built-in", "Use this one", cx)
                        .accessibility_label("Use the helper built into Sovra")
                        .self_start(),
                    busy,
                    cx,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.use_helper(
                        MemorySearchHelper::BuiltIn {
                            model: model.clone(),
                        },
                        cx,
                    );
                })),
                cx,
            ));
        }
        chooser = chooser
            .child(parts::caption(
                "memory-semantic-sends",
                "A helper from the list below belongs to the service named under it. Sovra then sends that service every saved detail, also corrected ones and those saved later, and what you ask. The service may charge for it. Nothing is downloaded.",
                cx,
            ))
            .child(
                div()
                    .id("memory-semantic-filter")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .child(
                        Input::new(&self.embedding_search)
                            .cleanable(true)
                            .aria_label("Find a search helper"),
                    ),
            );
        if candidates.is_empty() {
            chooser = chooser.child(parts::quiet(
                "memory-semantic-none",
                "No such helper. In Models you can refresh OpenRouter, look at an Ollama model made for search, or add one to another connection.",
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-semantic-models", "Open Models", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.show_models(cx))),
                    )
                    .into_any_element(),
                ),
                cx,
            ));
        }
        for (index, target) in candidates.iter().take(MOST_HELPERS).enumerate() {
            let selection = target.clone();
            chooser = chooser.child(crate::widgets::model_destination::choice(
                target,
                SharedString::from(format!("memory-semantic-destination-{index}")),
                design::resting(
                    design::calm_button(("memory-enable-semantic", index), "Use this one", cx)
                        .accessibility_label(format!(
                            "Use {} from {}",
                            target.key.model_id, target.base_url
                        ))
                        .self_start(),
                    busy,
                    cx,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.use_helper(MemorySearchHelper::Service(selection.clone()), cx);
                })),
                cx,
            ));
        }
        if candidates.len() > MOST_HELPERS {
            chooser = chooser.child(parts::caption(
                "memory-semantic-more",
                "These are the first 20. Type a name to find another.",
                cx,
            ));
        }
        chooser
            .child(h_flex().child(design::in_sight(
                Self::quiet_press("memory-cancel-semantic", "Cancel", cx).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.choosing = false;
                        cx.notify();
                    },
                )),
            )))
            .into_any_element()
    }
}
