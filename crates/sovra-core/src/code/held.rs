//! What can change while a helper works, and when the change takes hold.
//!
//! How much it asks applies at once: its next step is judged by the new mode, and
//! a step already waiting for the person runs straight away when the new mode
//! allows it. Which model it uses and how hard it thinks cannot change under a
//! request that is running, so a choice made meanwhile is *held*: it is saved
//! with the agent at once and takes hold when the current step ends, before the
//! next request. Until then the control shows "<choice> from its next step".
//! Who does the coding can only change between requests.

use serde::{Deserialize, Serialize};

use super::Decision;

/// A setting whose change waits for the current step to end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeldSetting {
    /// Sovra's own helper's model.
    Model,
    /// How much Sovra's own helper thinks.
    Thinking,
    /// One of another helper's own choices, by the id it gave it.
    Engine(String),
}

impl HeldSetting {
    /// Whether Sovra's own helper reads this when its next request starts, rather
    /// than Sovra telling another helper.
    pub fn own_helper(&self) -> bool {
        matches!(self, Self::Model | Self::Thinking)
    }
}

/// One choice made while the helper works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldChoice {
    pub setting: HeldSetting,
    /// What is sent or saved: a model key, a level, an engine's value id.
    pub value: String,
    /// The choice in words, as its list shows it.
    pub shown: String,
    /// What the running step uses, so choosing it again takes the held one back.
    /// `None` when Sovra does not know it.
    pub in_use: Option<String>,
}

impl HeldChoice {
    /// The line under the control: `Grok 4 Fast from its next step`.
    pub fn caption(&self) -> String {
        held_caption(&self.shown)
    }
}

/// The line under a control whose new choice waits for the current step.
pub fn held_caption(shown: &str) -> String {
    format!("{shown} from its next step")
}

/// Every choice waiting for the current step to end, the latest per setting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldChoices {
    choices: Vec<HeldChoice>,
}

impl HeldChoices {
    /// Notes `value` for `setting`. `in_use` is what the running step uses; it is
    /// kept from the first choice, so picking it again later drops what was held
    /// instead of setting what is already in use.
    pub fn choose(
        &mut self,
        setting: HeldSetting,
        value: String,
        shown: String,
        in_use: Option<String>,
    ) {
        let in_use = match self.choices.iter().position(|held| held.setting == setting) {
            Some(at) => self.choices.remove(at).in_use,
            None => in_use,
        };
        if in_use.as_deref() == Some(value.as_str()) {
            return;
        }
        self.choices.push(HeldChoice {
            setting,
            value,
            shown,
            in_use,
        });
    }

    /// Drops what was held for `setting`: it was set some other way meanwhile.
    pub fn forget(&mut self, setting: &HeldSetting) -> bool {
        let before = self.choices.len();
        self.choices.retain(|held| held.setting != *setting);
        before != self.choices.len()
    }

    /// Takes the choices Sovra's own helper reads at its next request: by then they
    /// are in use. Returns whether any was held.
    pub fn own_helper_applied(&mut self) -> bool {
        let before = self.choices.len();
        self.choices.retain(|held| !held.setting.own_helper());
        before != self.choices.len()
    }

    /// Takes another helper's choices, oldest first, to tell it now.
    pub fn take_engine(&mut self) -> Vec<(String, String)> {
        let mut taken = Vec::new();
        self.choices.retain(|held| match &held.setting {
            HeldSetting::Engine(option) => {
                taken.push((option.clone(), held.value.clone()));
                false
            }
            HeldSetting::Model | HeldSetting::Thinking => true,
        });
        taken
    }

    pub fn get(&self, setting: &HeldSetting) -> Option<&HeldChoice> {
        self.choices.iter().find(|held| held.setting == *setting)
    }

    pub fn is_empty(&self) -> bool {
        self.choices.is_empty()
    }

    pub fn choices(&self) -> &[HeldChoice] {
        &self.choices
    }
}

/// Whether a step that waits for the person may run now that the mode changed:
/// only when the new mode allows every part of it. One it still asks about (or
/// refuses) keeps waiting for the person; nothing is refused on their behalf.
pub fn settled_by_mode(decisions: impl IntoIterator<Item = Decision>) -> bool {
    let mut any = false;
    for decision in decisions {
        if decision != Decision::Allow {
            return false;
        }
        any = true;
    }
    any
}

/// Why "Who does the coding" cannot change now, in one plain line. `waiting` when the
/// helper waits for the person's answer: then it is not working, and saying so would
/// blame it for a wait that is the person's to end.
pub fn switch_waits(helper: &str, waiting: bool) -> String {
    if waiting {
        format!("{helper} is waiting for your answer. Answer it, or stop it to switch now.")
    } else {
        format!("{helper} is working. You can switch when it finishes this step.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::{AskReason, DenyReason};

    fn engine(option: &str) -> HeldSetting {
        HeldSetting::Engine(option.to_owned())
    }

    #[test]
    fn a_choice_made_while_working_is_held_and_named_for_its_next_step() {
        let mut held = HeldChoices::default();
        held.choose(
            engine("model"),
            "fast".into(),
            "Grok 4 Fast".into(),
            Some("big".into()),
        );
        let choice = held.get(&engine("model")).expect("held");
        assert_eq!(choice.caption(), "Grok 4 Fast from its next step");
        assert_eq!(choice.in_use.as_deref(), Some("big"));
    }

    #[test]
    fn the_latest_choice_wins_and_choosing_what_is_in_use_drops_it() {
        let mut held = HeldChoices::default();
        held.choose(
            engine("effort"),
            "high".into(),
            "High".into(),
            Some("low".into()),
        );
        held.choose(engine("effort"), "medium".into(), "Medium".into(), None);
        let choice = held.get(&engine("effort")).expect("held");
        assert_eq!(choice.value, "medium");
        // What the running step uses is remembered from the first choice.
        assert_eq!(choice.in_use.as_deref(), Some("low"));
        held.choose(engine("effort"), "low".into(), "Low".into(), None);
        assert!(held.is_empty());
    }

    #[test]
    fn choosing_what_is_already_in_use_holds_nothing() {
        let mut held = HeldChoices::default();
        held.choose(
            HeldSetting::Thinking,
            "low".into(),
            "Low".into(),
            Some("low".into()),
        );
        assert!(held.is_empty());
    }

    #[test]
    fn the_engine_hears_its_own_choices_in_order_and_the_own_helper_keeps_its() {
        let mut held = HeldChoices::default();
        held.choose(engine("model"), "fast".into(), "Fast".into(), None);
        held.choose(HeldSetting::Model, "openai/gpt".into(), "gpt".into(), None);
        held.choose(engine("effort"), "high".into(), "High".into(), None);
        assert_eq!(
            held.take_engine(),
            vec![
                ("model".to_owned(), "fast".to_owned()),
                ("effort".to_owned(), "high".to_owned())
            ]
        );
        assert!(held.get(&HeldSetting::Model).is_some());
        assert!(held.own_helper_applied());
        assert!(held.is_empty());
        assert!(!held.own_helper_applied());
    }

    #[test]
    fn a_choice_set_another_way_is_forgotten() {
        let mut held = HeldChoices::default();
        held.choose(engine("model"), "fast".into(), "Fast".into(), None);
        assert!(held.forget(&engine("model")));
        assert!(!held.forget(&engine("model")));
        assert_eq!(held.take_engine(), Vec::<(String, String)>::new());
    }

    #[test]
    fn a_waiting_step_runs_only_when_the_new_mode_allows_all_of_it() {
        assert!(settled_by_mode([Decision::Allow]));
        assert!(settled_by_mode([Decision::Allow, Decision::Allow]));
        assert!(!settled_by_mode([
            Decision::Allow,
            Decision::Ask(AskReason::Mode)
        ]));
        assert!(!settled_by_mode([Decision::Deny(DenyReason::Rule)]));
        // A step Sovra cannot judge always waits for the person.
        assert!(!settled_by_mode([]));
    }

    #[test]
    fn the_switch_waits_line_names_the_helper() {
        assert_eq!(
            switch_waits("Grok", false),
            "Grok is working. You can switch when it finishes this step."
        );
        // Waiting for the person is not working: the line says the true state.
        assert_eq!(
            switch_waits("Sovra", true),
            "Sovra is waiting for your answer. Answer it, or stop it to switch now."
        );
    }
}
