//! The choices for a run: the starting point, how thorough to be, the group,
//! the name and the one Start button.

use super::{
    TrainingView, facts,
    form::{GroupChoice, SourceChoice},
    parts, words,
};
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use gpui_kit::component::{
    Disableable as _, Selectable as _, Sizable as _, button::ButtonVariants as _, h_flex,
    input::Input, switch::Switch, v_flex,
};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::{
    group::GroupId,
    training::{BASE_MODELS, BaseModel, ModelOrigin, TrainingBase, TrainingPreset},
};

/// Continue-from rows shown before "Show all".
const CONTINUE_PREVIEW: usize = 3;

fn base_id(model: BaseModel) -> &'static str {
    match model {
        BaseModel::Starter => "training-base-starter",
        BaseModel::Small => "training-base-small",
        BaseModel::Medium => "training-base-medium",
        BaseModel::Large => "training-base-large",
    }
}

fn preset_id(preset: TrainingPreset) -> &'static str {
    match preset {
        TrainingPreset::Quick => "training-preset-quick",
        TrainingPreset::Balanced => "training-preset-balanced",
        TrainingPreset::Thorough => "training-preset-thorough",
    }
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

impl TrainingView {
    pub(super) fn base_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let locked = self.locked();
        let mut card = parts::card(self.compact(), cx)
            .child(parts::heading("training-base-title", "Starting point", cx))
            .child(parts::body(
                "Pick the size of model to teach. Bigger models learn more and take longer.",
                cx,
            ));
        let option = |name: SharedString, lines: Vec<String>, button: gpui_kit::AnyElement| {
            let mut words = v_flex()
                .prefer_width(t.layout.card_min_width)
                .gap(t.space.hair)
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(name),
                );
            for line in lines {
                words = words.child(parts::caption(line, cx));
            }
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .p(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .child(words)
                .child(h_flex().flex_shrink_0().max_w_full().child(button))
        };
        for row in BASE_MODELS {
            let model = row.model;
            let chosen = self.form.base == TrainingBase::Fresh(model);
            let architecture = row.architecture;
            let mut lines = vec![
                row.summary.to_owned(),
                format!(
                    "{} values to learn, saved as {}.",
                    words::count(architecture.parameters() as u64),
                    words::file_size(architecture.file_len() as u64)
                ),
            ];
            if let Some(hardware) = &self.state.hardware {
                lines.push(if hardware.recommended_model() == model {
                    "Recommended for this computer.".to_owned()
                } else if hardware.comfortable(model) {
                    "Comfortable on this computer.".to_owned()
                } else {
                    "Likely to be slow on this computer.".to_owned()
                });
            }
            let button =
                design::button(base_id(model), if chosen { "Chosen" } else { "Choose" }, cx)
                    .accessibility_label(if chosen {
                        format!("{}: chosen", row.title)
                    } else {
                        format!("Choose {}", row.title)
                    })
                    .selected(chosen)
                    .disabled(locked)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.choose_base(TrainingBase::Fresh(model), cx);
                    }))
                    .into_any_element();
            card = card.child(option(row.title.into(), lines, button));
        }
        let models = &self.state.models;
        if !models.is_empty() {
            card = card.child(parts::caption(
                "Or teach one of your models some more. It keeps its size.",
                cx,
            ));
            let shown = if self.all_models_listed {
                models.len()
            } else {
                CONTINUE_PREVIEW
            };
            for (index, model) in models.iter().enumerate().take(shown) {
                let id = model.card.id;
                let chosen = self.form.base == TrainingBase::Continue(id);
                let origin = match model.card.origin {
                    ModelOrigin::TrainedHere => "trained here".to_owned(),
                    ModelOrigin::Received { .. } => format!("from {}", model.card.trained_by),
                };
                let lines = vec![format!(
                    "{} model, {} rounds so far, {origin}.",
                    model.card.base.info().title,
                    words::count(model.card.rounds.into())
                )];
                let button = design::button(
                    ("training-base-continue", index),
                    if chosen { "Chosen" } else { "Continue this" },
                    cx,
                )
                .accessibility_label(if chosen {
                    format!("Continue from {}: chosen", model.card.name)
                } else {
                    format!("Continue from {}", model.card.name)
                })
                .selected(chosen)
                .disabled(locked)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.choose_base(TrainingBase::Continue(id), cx);
                }))
                .into_any_element();
                card = card.child(option(
                    format!("Continue from {}", model.card.name).into(),
                    lines,
                    button,
                ));
            }
            if models.len() > CONTINUE_PREVIEW {
                card = card.child(
                    h_flex().min_w_0().flex_wrap().child(
                        design::button(
                            "training-base-more",
                            if self.all_models_listed {
                                "Show fewer".to_owned()
                            } else {
                                format!("Show all {} models", models.len())
                            },
                            cx,
                        )
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.all_models_listed = !view.all_models_listed;
                            cx.notify();
                        })),
                    ),
                );
            }
        }
        card.id("training-base").test_support()
    }

    pub(super) fn preset_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let locked = self.locked();
        let facts = facts(&self.state, &self.unknown_hardware, self.pasted);
        let helpers = self.form.group(facts).map(|group| self.called(group));
        let architecture = self.form.architecture(&self.state.models);
        let mut options = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_stretch()
            .gap(t.space.small);
        for preset in TrainingPreset::ALL {
            let chosen = self.form.preset == Some(preset);
            let estimate = match (
                &self.state.hardware,
                architecture,
                self.form.recommended(preset, facts),
            ) {
                (Some(hardware), Some(architecture), Some(settings)) => {
                    let time = capitalised(&words::duration(
                        hardware.rough_duration_ms(architecture, &settings),
                    ));
                    match &helpers {
                        Some(group) => {
                            format!("{time} on this computer, less with {group} helping.")
                        }
                        None => format!("{time} on this computer."),
                    }
                }
                _ => "The time appears once this computer has been checked.".to_owned(),
            };
            options = options.child(
                v_flex()
                    .prefer_width(t.layout.card_min_width)
                    .gap(t.space.compact)
                    .p(t.space.small)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        h_flex().min_w_0().flex_wrap().child(
                            design::button(preset_id(preset), preset.title(), cx)
                                .accessibility_label(if chosen {
                                    format!("{}: chosen", preset.title())
                                } else {
                                    format!("Choose {}", preset.title())
                                })
                                .selected(chosen)
                                .disabled(locked)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.choose_preset(preset, cx);
                                })),
                        ),
                    )
                    .child(parts::body(preset.summary(), cx))
                    .child(parts::caption(estimate, cx)),
            );
        }
        let mut card = parts::card(self.compact(), cx)
            .child(parts::heading(
                "training-presets-title",
                "How thorough?",
                cx,
            ))
            .child(options);
        if self.form.preset.is_none() {
            card = card.child(parts::status(
                "training-preset-custom",
                "Custom: your own Advanced settings are in use. Choose one above to go back to recommended ones.",
                cx,
            ));
        }
        card.id("training-presets").test_support()
    }

    fn group_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let mut section = v_flex().w_full().min_w_0().gap(t.space.small);
        let groups = &self.state.groups;
        if groups.is_empty() {
            return section.child(parts::caption(
                "Create or join a group in Groups to train together and give everyone the finished model.",
                cx,
            ));
        }
        let several = self.state.several_groups();
        let facts = facts(&self.state, &self.unknown_hardware, self.pasted);
        let capable = self.form.group_capable(&self.state.models);
        let chosen = self.form.group(facts);
        let asks_which = self.form.asks_which(facts);
        let on = chosen.is_some() || asks_which;
        let label = match chosen {
            _ if !several => "Train with my group".to_owned(),
            Some(group) => format!("Train with {}", group.name),
            None => "Train with one of my groups".to_owned(),
        };
        let may_switch = !self.locked() && capable;
        // The words stand beside the switch, so that a long name of a group wraps.
        section = section.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .child(
                    Switch::new("training-group-switch")
                        .flex_shrink_0()
                        .checked(on)
                        .accessibility_label(format!("{label}: {}", if on { "on" } else { "off" }))
                        .disabled(!may_switch)
                        .on_click(cx.listener(|view, checked: &bool, _, cx| {
                            view.switch_group(*checked, cx);
                        })),
                )
                .child(
                    div()
                        .id("training-group-switch-words")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(parts::body(label, cx))
                        .when(may_switch, |words| {
                            words.cursor_pointer().on_click(
                                cx.listener(move |view, _, _, cx| view.switch_group(!on, cx)),
                            )
                        }),
                ),
        );
        if on && (several || asks_which) {
            section = section.child(self.which_group(chosen.map(|group| group.id), cx));
        }
        let only = if several { None } else { groups.first() };
        section = section.child(parts::body(
            match chosen.or(only) {
                _ if !capable => format!(
                    "This model is too large for other computers to help train, so it trains on this computer. When it is done, press {} in Your models to give it to everyone.",
                    if several {
                        "Share with a group"
                    } else {
                        "Share with my group"
                    }
                ),
                Some(group) => format!(
                    "Computers in {} that have turned on Help the group train will join in automatically, and everyone in the group gets the finished model. To help, they are sent pieces of the text you chose.{}",
                    group.name,
                    if several {
                        " Nothing goes to your other groups."
                    } else {
                        ""
                    }
                ),
                None if asks_which => {
                    "Only the group you choose is sent pieces of your text, and only it gets the finished model.".to_owned()
                }
                None => "Off: this computer trains alone and nothing is sent. Turn it on to choose the group that helps and gets the finished model.".to_owned(),
            },
            cx,
        ));
        if several && chosen.is_some() && self.form.source == SourceChoice::Knowledge {
            section = section.child(parts::status(
                "training-group-words",
                "What you marked that can hold words from another group is left out.",
                cx,
            ));
        }
        let Some(group) = chosen.or(only) else {
            return section;
        };
        let mut members = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx);
        let helping = group.helpers();
        let summary = if group.peers.is_empty() {
            format!(
                "No other computers are in {} yet. Add one in Groups.",
                group.name
            )
        } else {
            format!(
                "{} other {} in {}, {} helping now.",
                group.peers.len(),
                if group.peers.len() == 1 {
                    "computer"
                } else {
                    "computers"
                },
                group.name,
                helping
            )
        };
        members = members.child(parts::caption(summary.clone(), cx));
        for peer in &group.peers {
            let mut facts = vec![if peer.online { "online" } else { "away" }.to_owned()];
            if peer.helping {
                facts.push("helping now".to_owned());
            }
            if peer.rounds > 0 {
                facts.push(format!("{} rounds given", words::count(peer.rounds.into())));
            }
            members = members.child(parts::body(
                format!("{} · {}", peer.name, facts.join(" · ")),
                cx,
            ));
        }
        section.child(
            members
                .id("training-group-members")
                .test_support()
                .role(Role::Status)
                .aria_label(summary),
        )
    }

    /// The names of the groups, to choose one of them.
    fn which_group(
        &self,
        chosen: Option<GroupId>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let locked = self.locked();
        let mut names = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        for (index, group) in self.state.groups.iter().enumerate() {
            let (id, is_chosen) = (group.id, chosen == Some(group.id));
            names = names.child(
                design::button(("training-group-choice", index), group.name.clone(), cx)
                    .accessibility_label(if is_chosen {
                        format!("Train with {}: chosen", group.name)
                    } else {
                        format!("Train with {}", group.name)
                    })
                    .selected(is_chosen)
                    .toggled(is_chosen)
                    .disabled(locked)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.form.group_choice = GroupChoice::With(id);
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .id("training-group-which")
            .test_support()
            .role(Role::Group)
            .aria_label("Which group?")
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(parts::caption("Which group?", cx))
            .child(names)
    }

    fn switch_group(&mut self, on: bool, cx: &mut Context<Self>) {
        self.form
            .switch_group(on, facts(&self.state, &self.unknown_hardware, self.pasted));
        cx.notify();
    }

    pub(super) fn start_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let locked = self.locked();
        let problem = self.problem();
        let start = if self.state.plan.is_some() {
            "Start new training"
        } else {
            "Start training"
        };
        let group = self
            .form
            .group(facts(&self.state, &self.unknown_hardware, self.pasted))
            .filter(|_| self.state.several_groups());
        let start = match group {
            Some(group) => format!("{start} with {}", group.name),
            None => start.to_owned(),
        };
        let mut card = parts::card(self.compact(), cx)
            .child(parts::heading("training-start-title", "Start", cx))
            .child(self.group_section(cx))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(parts::caption("Name for your model", cx))
                    .child(
                        Input::new(&self.name)
                            .id("training-name")
                            .aria_label("Name for your model")
                            .disabled(locked)
                            .w_full(),
                    ),
            );
        if let Some(problem) = &problem
            && !self.state.phase.busy()
        {
            card = card.child(parts::alert("training-plan-problem", problem.clone(), cx));
        }
        card.child(
            h_flex().min_w_0().flex_wrap().gap(t.space.small).child(
                design::button("training-start", start, cx)
                    .primary()
                    .disabled(locked || problem.is_some())
                    .on_click(cx.listener(|view, _, _, cx| view.start(cx))),
            ),
        )
        .child(parts::caption(
            "You can pause whenever you like. Progress is saved as it goes, and training waits while you chat. Starting again keeps the model from the run before.",
            cx,
        ))
        .id("training-start-card")
        .test_support()
    }
}
