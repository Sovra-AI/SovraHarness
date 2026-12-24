//! What opens inside the pane: the card of what a workflow can do, its kept
//! versions, one step read in full, the chooser for a new step, and the
//! questions asked before something that matters (deleting, restoring, and
//! using a version that can do more).
//!
//! Every sheet has a heading and **Close**, takes the keyboard when it opens,
//! and closes with Escape.

use gpui_kit::component::{
    Disableable as _, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::workflow_desk::{DeskCommand, VersionRow, WorkflowView};
use sovra_core::workflows::{Slot, Step, StepId, pickable_actions};

use super::steps_read::{findings_for, sign_of};
use super::{Sheet, WorkflowPane};
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::workflow_panel::new_step::{StepKind, cannot_add};
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::words;

fn named(name: String) -> ElementId {
    ElementId::Name(SharedString::from(name))
}

impl WorkflowPane {
    /// The sheet that is open. Call only while one is.
    pub(super) fn sheet(&self, view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        match &self.sheet {
            Sheet::None => div().into_any_element(),
            Sheet::CanDo => self.frame(
                "workflow-card",
                "What this can do",
                Self::card(view, cx),
                cx,
            ),
            Sheet::Versions { restore } => self.frame(
                "workflow-versions-sheet",
                "Versions",
                self.versions(view, *restore, cx),
                cx,
            ),
            Sheet::Step { step, removing } => self.frame(
                "workflow-step-sheet",
                view.definition
                    .numbers()
                    .get(step)
                    .map_or_else(|| "This step".to_owned(), |number| format!("Step {number}")),
                self.step(view, step, *removing, cx),
                cx,
            ),
            Sheet::When => self.frame("workflow-when-sheet", "When", Self::when(view, cx), cx),
            Sheet::AddStep {
                slot,
                place,
                actions,
            } => self.frame(
                "workflow-add-sheet",
                "Add a step",
                self.add(view, slot, place, *actions, cx),
                cx,
            ),
            Sheet::Delete { sure } => self.frame(
                "workflow-delete-sheet",
                "Delete this workflow?",
                Self::delete(view, *sure, cx),
                cx,
            ),
            Sheet::UseVersion => self.frame(
                "workflow-use-sheet",
                "This version can do more than the one in use",
                Self::use_version(view, cx),
                cx,
            ),
            Sheet::HelperBuilt => self.frame(
                "workflow-first-sheet",
                "Read what this can do before you turn it on",
                Self::helper_built(view, cx),
                cx,
            ),
        }
    }

    /// The outside of every sheet: its heading, Close, and the keyboard.
    fn frame(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        body: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let title = title.into();
        v_flex()
            .id(id)
            .test_support()
            .role(Role::Group)
            .aria_label(title.clone())
            .track_focus(&self.sheet_focus)
            // Holds the keyboard for the sheet; Tab goes on to its buttons.
            .tab_stop(false)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(parts::heading("workflow-sheet-title", title, cx).flex_1())
                    .child(
                        design::button("workflow-sheet-close", "Close", cx)
                            .small()
                            .flex_shrink_0()
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx))),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .max_w(t.layout.reading_width)
                    .gap(t.space.small)
                    .child(body),
            )
            .into_any_element()
    }

    /// What the workflow reads, changes and sends, and when it asks, in the
    /// card's own words; then what stops it being turned on, and what is
    /// worth knowing. None of the sentences is written here.
    fn card(view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut card = v_flex().w_full().min_w_0().gap(t.space.small);
        // The card writes itself as text: a line for each part, then what is
        // in it. Reading that keeps every word here the card's own.
        let text = view.card.text();
        let (mut part, mut item) = (0_usize, 0_usize);
        for line in text.lines().skip(1).filter(|line| !line.trim().is_empty()) {
            if let Some(entry) = line.strip_prefix("- ") {
                card = card.child(div().pl(t.space.medium).child(parts::words(
                    named(format!("workflow-card-line-{part}-{item}")),
                    entry.to_owned(),
                    Role::ListItem,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )));
                item += 1;
            } else {
                part += 1;
                item = 0;
                card = card.child(parts::words(
                    ("workflow-card-part", part),
                    line.trim_end_matches(':').to_owned(),
                    Role::Heading,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                ));
            }
        }
        card = card.child(parts::heading(
            "workflow-card-errors-title",
            "Before it can be turned on",
            cx,
        ));
        let mut errors = view.report.errors().peekable();
        if errors.peek().is_none() {
            card = card.child(parts::words(
                "workflow-card-no-errors",
                "Nothing in the workflow stops it being turned on.",
                Role::Note,
                TextRole::Body,
                Tone::Plain,
                cx,
            ));
        }
        for (at, finding) in errors.enumerate() {
            card = card.child(parts::signed(
                ("workflow-card-error", at),
                sign_of(finding),
                finding.message.clone(),
                cx,
            ));
        }
        let mut warnings = view.report.warnings().peekable();
        if warnings.peek().is_some() {
            card = card.child(parts::heading(
                "workflow-card-warnings-title",
                "Worth knowing",
                cx,
            ));
        }
        for (at, finding) in warnings.enumerate() {
            card = card.child(parts::signed(
                ("workflow-card-warning", at),
                Sign::WorthKnowing,
                finding.message.clone(),
                cx,
            ));
        }
        card.into_any_element()
    }

    fn versions(
        &self,
        view: &WorkflowView,
        restore: Option<u32>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut list = v_flex().w_full().min_w_0().gap(t.space.small);
        if view.versions.is_empty() {
            list = list.child(parts::words(
                "workflow-versions-none",
                "No version is kept yet. One is kept each time you turn the workflow on, and \
                 when you press Keep this version under More.",
                Role::Note,
                TextRole::Body,
                Tone::Plain,
                cx,
            ));
        }
        for (at, row) in view.versions.iter().enumerate() {
            list = list.child(self.version(at, row, view, restore == Some(row.version), cx));
        }
        if view.older_versions > 0 {
            list = list.child(parts::words(
                "workflow-versions-older",
                match view.older_versions {
                    1 => "and 1 older version".to_owned(),
                    more => format!("and {more} older versions"),
                },
                Role::Note,
                TextRole::Body,
                Tone::Quiet,
                cx,
            ));
        }
        list.into_any_element()
    }

    fn version(
        &self,
        at: usize,
        row: &VersionRow,
        view: &WorkflowView,
        asking: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let title = words::version_title(row);
        let when = words::when_words(&self.zone, row.kept_at);
        let version = row.version;
        // The working copy already is this version: there is nothing to restore.
        let same = row.hash == Some(view.hash);
        let mut entry =
            v_flex()
                .id(("workflow-version", at))
                .test_support()
                .role(Role::Group)
                .aria_label(format!("{title}, kept {when}"))
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .p(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .min_w_0()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(title.clone()),
                        )
                        .children(row.in_use.then(|| {
                            parts::tag(("workflow-version-in-use", at), "In use", true, cx)
                        })),
                )
                .child(parts::words(
                    ("workflow-version-about", at),
                    format!(
                        "Kept {when}. {} {}",
                        words::changed_by(row),
                        words::kept_why(row.why)
                    ),
                    Role::Note,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                ));
        if !row.widened.is_empty() {
            entry = entry.child(parts::words(
                ("workflow-version-widened-title", at),
                "What it could do that the version before could not:",
                Role::Note,
                TextRole::Body,
                Tone::Quiet,
                cx,
            ));
        }
        for (found, more) in row.widened.iter().enumerate() {
            entry = entry.child(parts::signed(
                named(format!("workflow-version-widened-{at}-{found}")),
                Sign::CanDo,
                more.clone(),
                cx,
            ));
        }
        if asking {
            return entry
                .child(parts::said(
                    "workflow-restore-ask",
                    format!(
                        "Bring {title} back as the workflow you are working on? The version in \
                         use does not change, and the workflow as it is now is kept as a version \
                         first, so nothing is lost."
                    ),
                    Role::Note,
                    Tone::Plain,
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button("workflow-restore-yes", "Restore it", cx)
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    pane.sheet = Sheet::Versions { restore: None };
                                    pane.ask(|id| DeskCommand::RestoreVersion { id, version }, cx);
                                })),
                        )
                        .child(
                            design::button("workflow-restore-no", "Not now", cx).on_click(
                                cx.listener(|pane, _, _, cx| {
                                    pane.sheet = Sheet::Versions { restore: None };
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .into_any_element();
        }
        if same {
            return entry
                .child(parts::words(
                    ("workflow-version-same", at),
                    "This is the workflow as it is now.",
                    Role::Note,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                ))
                .into_any_element();
        }
        entry
            .child(
                h_flex().w_full().min_w_0().flex_wrap().child(
                    design::button(("workflow-version-restore", at), "Restore this version", cx)
                        .small()
                        .accessibility_label(format!("Restore {title}"))
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.sheet = Sheet::Versions {
                                restore: Some(version),
                            };
                            cx.notify();
                        })),
                ),
            )
            .into_any_element()
    }

    /// One step, read only: its sentence, its marks in words, what it works
    /// with, what would put it back, what it still needs, and Remove.
    fn step(
        &self,
        view: &WorkflowView,
        step: &StepId,
        removing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut sheet = v_flex().w_full().min_w_0().gap(t.space.small);
        if let Some(line) = view
            .sentences
            .iter()
            .find(|line| line.step.as_ref() == Some(step))
        {
            sheet = sheet.child(parts::words(
                "workflow-step-sentence",
                line.text.clone(),
                Role::Note,
                TextRole::Reading,
                Tone::Plain,
                cx,
            ));
        }
        for (at, mark) in self.facts.marks.get(step).into_iter().flatten().enumerate() {
            sheet = sheet.child(parts::signed(
                ("workflow-step-mark", at),
                Sign::WorthKnowing,
                format!("{}.", mark.words()),
                cx,
            ));
        }
        let found = view.definition.find(step);
        if let Some(Step::Do(does)) = found
            && let Some(spec) = self.catalogue.get(&does.action)
        {
            sheet = sheet.child(parts::words(
                "workflow-step-touches",
                match &spec.sends_to {
                    Some(to) => format!("It works with: {}. It sends to: {to}.", spec.touches),
                    None => format!("It works with: {}.", spec.touches),
                },
                Role::Note,
                TextRole::Body,
                Tone::Plain,
                cx,
            ));
        }
        sheet = sheet.child(parts::words(
            "workflow-step-undo",
            self.facts
                .undo
                .get(step)
                .cloned()
                .unwrap_or_else(|| "There is nothing to put back for this step.".to_owned()),
            Role::Note,
            TextRole::Body,
            Tone::Plain,
            cx,
        ));
        for (at, finding) in findings_for(view, Some(step)).enumerate() {
            sheet = sheet.child(parts::signed(
                ("workflow-step-finding", at),
                sign_of(finding),
                finding.message.clone(),
                cx,
            ));
        }
        // Temporary (plan wave 2): remove this line once a step's contents can
        // be changed in the Steps tab.
        sheet = sheet.child(parts::words(
            "workflow-step-later",
            "You can move this step or remove it. Changing what it says is not here yet.",
            Role::Note,
            TextRole::Body,
            Tone::Quiet,
            cx,
        ));
        let inside = match found {
            Some(Step::If(branch)) => branch.then.len() + branch.otherwise.len(),
            Some(Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_)) | None => 0,
        };
        let remove = {
            let step = step.clone();
            cx.listener(move |pane, _, _, cx| pane.remove_step(&step, cx))
        };
        if removing {
            return sheet
                .child(parts::said(
                    "workflow-step-remove-ask",
                    match inside {
                        1 => "This If has 1 step inside it. Removing it removes that step too."
                            .to_owned(),
                        more => format!(
                            "This If has {more} steps inside it. Removing it removes them too."
                        ),
                    },
                    Role::Note,
                    Tone::Plain,
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::button("workflow-step-remove-yes", "Remove them all", cx)
                                .danger()
                                .on_click(remove),
                        )
                        .child(
                            design::button("workflow-step-remove-no", "Keep it", cx).on_click(
                                cx.listener(|pane, _, _, cx| {
                                    if let Sheet::Step { removing, .. } = &mut pane.sheet {
                                        *removing = false;
                                    }
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .into_any_element();
        }
        sheet
            .child(
                h_flex().w_full().min_w_0().flex_wrap().child(
                    design::button("workflow-step-remove", "Remove", cx)
                        .accessibility_label("Remove this step")
                        .on_click(remove),
                ),
            )
            .into_any_element()
    }

    fn when(view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        // The first line of a workflow is when it starts.
        let starts = view
            .sentences
            .iter()
            .find(|line| line.step.is_none())
            .map(|line| line.text.clone())
            .unwrap_or_default();
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(parts::words(
                "workflow-when-sentence",
                starts,
                Role::Note,
                TextRole::Reading,
                Tone::Plain,
                cx,
            ))
            // Temporary (plan wave 2): remove this line once when a workflow
            // starts can be changed here.
            .child(parts::words(
                "workflow-when-later",
                "Changing when a workflow starts is not here yet.",
                Role::Note,
                TextRole::Body,
                Tone::Quiet,
                cx,
            ))
            .into_any_element()
    }

    /// Choosing a kind of step for a gap, and for a Do, what it does.
    fn add(
        &self,
        view: &WorkflowView,
        slot: &Slot,
        place: &str,
        actions: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let busy = self.adding.is_some();
        let choice = |id: ElementId, title: &str, about: &str| {
            design::button(id, "", cx)
                .accessibility_label(format!("{title}. {about}"))
                .prefer_width(t.layout.card_min_width)
                .h_auto()
                .items_start()
                .justify_start()
                .whitespace_normal()
                .p(t.space.small)
                .rounded(t.radius.card)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .gap(t.space.hair)
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_left()
                                .whitespace_normal()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(title.to_owned()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_left()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .text_color(t.text_secondary)
                                .child(about.to_owned()),
                        ),
                )
        };
        let mut sheet = v_flex().w_full().min_w_0().gap(t.space.small);
        if !place.is_empty() {
            sheet = sheet.child(parts::words(
                "workflow-add-place",
                format!("Where it goes: {place}."),
                Role::Note,
                TextRole::Body,
                Tone::Quiet,
                cx,
            ));
        }
        let mut choices = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_stretch()
            .gap(t.space.small);
        if actions {
            sheet = sheet.child(parts::heading(
                "workflow-add-actions-title",
                "What should it do?",
                cx,
            ));
            for (at, action) in pickable_actions().into_iter().enumerate() {
                choices = choices.child(
                    choice(
                        ElementId::from(("workflow-add-action", at)),
                        action.title,
                        action.description,
                    )
                    .disabled(busy)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.add_step(StepKind::Do, Some(action), cx);
                    })),
                );
            }
            return sheet
                .child(choices)
                .child(
                    h_flex().w_full().min_w_0().child(
                        design::button("workflow-add-back", "Back", cx)
                            .small()
                            .accessibility_label("Back to the kinds of step")
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.back_out(cx);
                            })),
                    ),
                )
                .into_any_element();
        }
        let mut reasons = Vec::new();
        for kind in StepKind::ALL {
            let why_not = cannot_add(&view.definition, kind, slot);
            if let Some(why) = why_not {
                reasons.push((kind, why));
            }
            choices = choices.child(
                choice(
                    named(format!("workflow-add-{}", kind.key())),
                    kind.title(),
                    kind.about(),
                )
                .disabled(busy || why_not.is_some())
                .on_click(cx.listener(move |pane, _, _, cx| {
                    if kind == StepKind::Do {
                        if let Sheet::AddStep { actions, .. } = &mut pane.sheet {
                            *actions = true;
                        }
                        pane.keyboard = Some(super::Keyboard::Sheet);
                        cx.notify();
                    } else {
                        pane.add_step(kind, None, cx);
                    }
                })),
            );
        }
        sheet
            .child(choices)
            // Why a kind is greyed out, as a sentence anyone can read.
            .children(reasons.into_iter().map(|(kind, why)| {
                parts::words(
                    named(format!("workflow-add-{}-why", kind.key())),
                    why,
                    Role::Note,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                )
            }))
            .when(busy, |sheet| {
                sheet.child(parts::said(
                    "workflow-add-busy",
                    "Adding the step…",
                    Role::Status,
                    Tone::Quiet,
                    cx,
                ))
            })
            .into_any_element()
    }

    /// Delete asks twice, and a workflow that is on is turned off first.
    fn delete(view: &WorkflowView, sure: bool, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let title = &view.definition.title;
        let keep = design::button("workflow-delete-no", "Keep it", cx)
            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx)));
        let row = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        let sheet = v_flex().w_full().min_w_0().gap(t.space.small);
        if view.on {
            return sheet
                .child(parts::said(
                    "workflow-delete-on",
                    format!(
                        "“{title}” is on. A workflow that is on has to be turned off before it \
                         can be deleted, so that nothing is deleted while it is in use."
                    ),
                    Role::Note,
                    Tone::Plain,
                    cx,
                ))
                .child(
                    row.child(
                        design::button("workflow-delete-turn-off", "Turn it off", cx).on_click(
                            cx.listener(|pane, _, _, cx| {
                                pane.ask(|id| DeskCommand::TurnOff { id }, cx);
                            }),
                        ),
                    )
                    .child(keep),
                )
                .into_any_element();
        }
        let (words, yes) = if sure {
            (
                format!(
                    "Are you sure? Sovra has no way to bring “{title}” back once it is deleted."
                ),
                "Yes, delete it",
            )
        } else {
            (
                format!(
                    "“{title}” will be taken off your Workflows page and out of your saved \
                     work, with every version kept of it."
                ),
                "Delete",
            )
        };
        sheet
            .child(parts::said(
                if sure {
                    "workflow-delete-sure"
                } else {
                    "workflow-delete-ask"
                },
                words,
                Role::Note,
                Tone::Plain,
                cx,
            ))
            .child(
                row.child(
                    design::button("workflow-delete-yes", yes, cx)
                        .danger()
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            if sure {
                                pane.ask(|id| DeskCommand::Delete { id }, cx);
                            } else {
                                pane.sheet = Sheet::Delete { sure: true };
                                pane.keyboard = Some(super::Keyboard::Sheet);
                                cx.notify();
                            }
                        })),
                )
                .child(keep),
            )
            .into_any_element()
    }

    /// What this version can do that the one in use cannot, shown before it
    /// is put into use, and asked once.
    fn use_version(view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .children(view.widened_since_on.iter().enumerate().map(|(at, more)| {
                parts::signed(
                    ("workflow-use-widens", at),
                    Sign::CanDo,
                    more.words.clone(),
                    cx,
                )
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("workflow-use-yes", "Use this version", cx)
                            .on_click(cx.listener(|pane, _, _, cx| pane.turn_on(true, cx))),
                    )
                    .child(
                        design::button("workflow-use-no", "Not now", cx)
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx))),
                    ),
            )
            .into_any_element()
    }

    /// Sovra's helper built parts of this workflow and it has never been on.
    /// Nobody was asked about those changes one by one, so everything the
    /// workflow can do is shown before the first turn-on, and asked once.
    fn helper_built(view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(parts::said(
                "workflow-first-why",
                HELPER_BUILT,
                Role::Note,
                Tone::Plain,
                cx,
            ))
            .child(Self::card(view, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("workflow-first-yes", "Turn it on", cx)
                            .on_click(cx.listener(|pane, _, _, cx| pane.turn_on(true, cx))),
                    )
                    .child(
                        design::button("workflow-first-no", "Not now", cx)
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx))),
                    ),
            )
            .into_any_element()
    }
}

/// What a person is told about a workflow Sovra's helper built parts of,
/// until they turn it on for the first time. The words are the ones the
/// desk's own contract gives for it (`WorkflowView::helper_built`).
pub(super) const HELPER_BUILT: &str =
    "Sovra's helper built parts of this. Read what it can do before you turn it on.";
