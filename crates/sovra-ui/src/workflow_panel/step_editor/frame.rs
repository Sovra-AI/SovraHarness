//! What stands round the fields of an open card, whatever they are: what is in
//! the way of the step with what puts it right, why a change was not made, the
//! question about text that is not saved, and **Remove** and **More** under it.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement, Render, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::workflows::{Finding, FindingKind, Severity, Slot, StepId};

use super::super::fixes::{Clock, Fix, asks_the_app};
use super::super::parts::{pressed_once, shown};
use super::super::words::visible;
use super::kinds::Fields;
use super::{
    BoxKind, Closing, EditorSubject, FieldId, FieldNames, NEW, Refused, StepEditor,
    StepEditorEvent, TextBox, shortened,
};
use crate::design::{self, SovraStyled as _, TextRole};

impl StepEditor {
    /// The question asked once when Close would drop text that is not saved.
    fn leaving_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let unsaved = self.unsaved();
        let first = unsaved
            .first()
            .filter(|_| self.closing == Closing::Asking)?;
        let named = self.names.get(*first).map_or_else(
            || "a field".to_owned(),
            |name| format!("\u{201c}{name}\u{201d}"),
        );
        let of = match first.0.strip_prefix("step:") {
            // Which card it is goes without saying while it is this one.
            _ if first.0 == self.subject_key() => None,
            Some(step) => self
                .titles
                .get(&StepId::from(step))
                .map(|title| format!(" of \u{201c}{title}\u{201d}")),
            None => Some(" of what starts this workflow".to_owned()),
        }
        .unwrap_or_default();
        let others = match unsaved.len() - 1 {
            0 => String::new(),
            1 => " and 1 other field".to_owned(),
            more => format!(" and {more} other fields"),
        };
        let asked = SharedString::from(format!(
            "What you typed in {named}{of}{others} cannot be used as it is, so it is not saved."
        ));
        let t = design::tokens(cx);
        Some(
            Self::card_note("workflow-step-leave".into(), Role::Alert, asked.clone(), cx)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(shown(asked)),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button("workflow-step-leave-no", "Keep editing", cx)
                                .on_click(pressed_once(cx.listener(|this, _, _, cx| {
                                    this.stay();
                                    this.wants_focus = true;
                                    cx.notify();
                                })))
                                .map(design::in_sight),
                        )
                        .child(
                            design::button("workflow-step-leave-yes", "Leave it", cx)
                                .ghost()
                                .accessibility_label("Leave it. What you typed is not saved")
                                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                                .map(design::in_sight),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Something a person has to see before they go on, set apart from the
    /// fields.
    fn card_note(
        id: SharedString,
        role: Role,
        said: SharedString,
        cx: &App,
    ) -> impl IntoElement + ParentElement + use<> {
        let t = design::tokens(cx);
        design::announced(
            v_flex()
                .id(id)
                .test_support()
                .role(role)
                .aria_label(shown(said)),
        )
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .p(t.space.small)
        .rounded(t.board.field_radius)
        .bg(t.board.you_soft)
    }

    /// A press that puts something right, under the words that say what is
    /// wrong. The words go on to a second line where one has no room.
    pub(super) fn fix_button(
        id: impl Into<SharedString>,
        icon: IconName,
        words: impl Into<SharedString>,
        cx: &App,
    ) -> Button {
        let t = design::tokens(cx);
        let words = words.into();
        design::text_button(id.into(), "", cx)
            .icon(
                Icon::new(icon)
                    .size(t.board.icon_small)
                    .text_color(cx.theme().link),
            )
            .justify_start()
            .accessibility_label(words.clone())
            .child(div().min_w_0().whitespace_normal().text_left().child(words))
    }

    // -----------------------------------------------------------------------
    // What the checker found
    // -----------------------------------------------------------------------

    /// What the checker found about the card shown, without the blanks: a
    /// blank is said by the field that is blank. A question that has a path
    /// for each answer is one card with them.
    pub(super) fn findings(&self) -> Vec<&Finding> {
        let step = self.step_id();
        let paths = step
            .and_then(|step| self.definition.paths_of(step))
            .map(|paths| &paths.id);
        self.report
            .findings
            .iter()
            .filter(|finding| match (&self.subject, step) {
                (Some(EditorSubject::Step(_)), Some(step)) => {
                    let of_this_card = finding
                        .step
                        .as_ref()
                        .is_some_and(|found| found == step || Some(found) == paths);
                    of_this_card && finding.kind != FindingKind::Blank
                }
                (Some(EditorSubject::When | EditorSubject::Limits), _) => {
                    finding.step.is_none()
                        && matches!(
                            finding.kind,
                            FindingKind::StartTime | FindingKind::Limits | FindingKind::Waiting
                        )
                }
                (Some(EditorSubject::Step(_) | EditorSubject::NewStep(_)) | None, _) => false,
            })
            .collect()
    }

    /// The input of a step a finding is about, when it has a field. The
    /// finding names it; its words may quote a file or a step that is called
    /// like another field.
    fn input_named<'a>(finding: &'a Finding, inputs: &FieldNames) -> Option<&'a str> {
        finding
            .input
            .as_deref()
            .filter(|name| inputs.contains(*name))
    }

    /// The findings to show beside the input called `input`.
    pub(super) fn findings_beside(&self, input: &str, all: &FieldNames) -> Vec<&Finding> {
        self.findings()
            .into_iter()
            .filter(|finding| Self::input_named(finding, all) == Some(input))
            .collect()
    }

    /// Gives a run the time to reach the date `step` waits for.
    fn give_time(&mut self, step: &StepId, cx: &mut Context<Self>) {
        let edits = self.ahead.give_time_to_reach(step, self.now, &self.zone);
        if let Some(edits) = edits {
            self.send(&FieldId::WaitKind, edits, cx);
        }
    }

    /// A finding as a line, with a button to each part it can be put right
    /// in that is not the one on screen.
    pub(super) fn finding_line(
        &self,
        id: &str,
        finding: &Finding,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let (icon, ink) = match finding.severity {
            Severity::Error => (IconName::CircleAlert, t.board.you),
            Severity::Warning => (IconName::Info, t.text_secondary),
        };
        let line = Self::line(
            id.to_owned(),
            icon,
            Some(ink),
            self.names().found(finding),
            Role::Note,
            cx,
        );
        let clock = Clock {
            now: self.now,
            zone: &self.zone,
        };
        let ways = Fix::all(finding, &self.definition, &self.apps, clock)
            .into_iter()
            .filter(|fix| match fix {
                Fix::Open(subject) => self.subject.as_ref() != Some(subject),
                // The card shown has what its app changed further down.
                Fix::LookAgain { step, .. } => self.step_id() != Some(step),
                Fix::MoreTime { .. }
                | Fix::AddQuestion { .. }
                | Fix::Allow { .. }
                | Fix::UseAgain { .. }
                | Fix::Connect { .. } => true,
                Fix::Rename => false,
            })
            .map(|fix| {
                let words = fix.words();
                (fix, words)
            });
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.hair)
            .child(line)
            .children(ways.enumerate().map(|(at, (fix, words))| {
                Self::fix_button(format!("{id}-go-{at}"), IconName::ArrowRight, words, cx)
                    .on_click(pressed_once(cx.listener(
                        move |this, _, _, cx| match &fix {
                            Fix::Open(subject) => cx.emit(StepEditorEvent::GoTo(subject.clone())),
                            Fix::LookAgain { step, .. } => {
                                cx.emit(StepEditorEvent::GoTo(EditorSubject::Step(step.clone())));
                            }
                            Fix::MoreTime { step, .. } => this.give_time(step, cx),
                            Fix::AddQuestion { step } => this.ask_before(step, cx),
                            Fix::Allow { .. } | Fix::UseAgain { .. } => {
                                if let Some(command) = asks_the_app(&fix, &this.apps) {
                                    this.ask_app(command, cx);
                                }
                            }
                            Fix::Connect { app, .. } => this.connect(app, cx),
                            Fix::Rename => {}
                        },
                    )))
                    .map(design::in_sight)
            }))
            .into_any_element()
    }

    /// What stands over the fields: a refusal that belongs to no field, what
    /// the last change did, and what the checker found that belongs to no
    /// field.
    pub(super) fn top_notes(
        &self,
        beside_fields: &FieldNames,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut notes = Vec::new();
        if let Some(refused) = &self.refused
            && refused.subject == self.subject_key()
            && refused.field.is_none()
        {
            notes.push(Self::refusal_card(
                "workflow-step-refused".to_owned(),
                "Not changed.",
                refused,
                cx,
            ));
        }
        if let Some(notice) = &self.notice {
            notes.push(Self::line(
                "workflow-step-notice".to_owned(),
                IconName::Info,
                None,
                notice.to_string(),
                Role::Status,
                cx,
            ));
        }
        let mut shown = 0;
        for finding in self.findings() {
            if Self::input_named(finding, beside_fields).is_some() {
                continue;
            }
            notes.push(self.finding_line(&format!("workflow-step-finding-{shown}"), finding, cx));
            shown += 1;
        }
        notes
    }

    // -----------------------------------------------------------------------
    // Why a change was not made
    // -----------------------------------------------------------------------

    /// Why a change made in another card was refused, said over the one the
    /// person has gone on to, with what it is about.
    fn refused_elsewhere(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let refused = self
            .refused
            .as_ref()
            .filter(|refused| refused.subject != self.subject_key())?;
        let step = refused.subject.strip_prefix("step:").map(StepId::from);
        let lead = match step.and_then(|step| self.titles.get(&step)) {
            Some(title) => format!("Your change to \u{201c}{title}\u{201d} was not made."),
            None if refused.subject == "when" => {
                "Your change to what starts this workflow was not made.".to_owned()
            }
            None if refused.subject == NEW => "The new step was not added.".to_owned(),
            None => "Your last change was not made.".to_owned(),
        };
        Some(Self::refusal_card(
            "workflow-step-refused-elsewhere".to_owned(),
            &lead,
            refused,
            cx,
        ))
    }

    /// `lead` says what was not done, before the reason.
    fn refusal_card(id: String, lead: &str, refused: &Refused, cx: &Context<Self>) -> AnyElement {
        let editor = cx.weak_entity();
        // A reason can repeat the words that were refused.
        let said = shown(match &refused.fix {
            Some(fix) => format!("{lead} {} {fix}", refused.reason),
            None => format!("{lead} {}", refused.reason),
        });
        div()
            .relative()
            .w_full()
            .min_w_0()
            .child(design::sight_probe(move |sight, window, cx| {
                let moved = editor
                    .update(cx, |editor, _| editor.refusal_drawn(sight))
                    .unwrap_or(false);
                if moved {
                    // The board was placed already, so it moves in the next frame.
                    window.on_next_frame(|window, _| window.refresh());
                }
            }))
            .child(
                Self::card_note(id.into(), Role::Alert, said.clone(), cx)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(cx.theme().foreground)
                            .child(said),
                    )
                    .children(refused.with_a_question.is_some().then(|| {
                        design::button("workflow-step-add-question", "Add the question", cx)
                            .accessibility_label(
                                "Add the question before this step, and make the change",
                            )
                            .on_click(pressed_once(
                                cx.listener(|this, _, _, cx| this.add_the_question(cx)),
                            ))
                            .map(design::in_sight)
                    })),
            )
            .into_any_element()
    }

    /// What is said under one field: why its text cannot be used, why the
    /// last change made from it was refused, and what somebody else made of it
    /// while the person was typing.
    pub(super) fn field_notes(&self, field: &FieldId, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let key = self.key(field);
        let dom = field.dom();
        let mut notes = Vec::new();
        if let Some(refused) = &self.refused
            && refused.subject == key.0
            && refused.field.as_ref() == Some(field)
        {
            notes.push(Self::refusal_card(
                format!("{dom}-refused"),
                "Not changed.",
                refused,
                cx,
            ));
        }
        if let Some(why) = self.problems.get(&key) {
            notes.push(Self::line(
                format!("{dom}-problem"),
                IconName::CircleAlert,
                Some(t.board.failed),
                why.to_string(),
                Role::Alert,
                cx,
            ));
        }
        // Sovra's helper, or Undo, may change the workflow under a box a
        // person is typing in. Their words stay, and are said to replace what
        // is there now.
        if let Some(draft) = self.drafts.get(&key)
            && let (Some(over), Some(known)) = (draft.over.as_deref(), self.fields.get(field))
            && over != known.given
        {
            let words = if known.given.is_empty() {
                "This was emptied while you were typing. What you typed is kept.".to_owned()
            } else {
                let now = match known.input {
                    TextBox::Line(_) | TextBox::Lines(_) => shortened(&known.given),
                    TextBox::Rich(_) => shortened(&self.said(&known.given)),
                };
                format!(
                    "This was changed to \u{201c}{now}\u{201d} while you were typing. What you \
                     typed replaces that."
                )
            };
            notes.push(Self::line(
                format!("{dom}-changed"),
                IconName::Info,
                None,
                words,
                Role::Note,
                cx,
            ));
        }
        if let Some(unseen) = self
            .fields
            .get(field)
            .and_then(|known| known.unseen.as_deref())
        {
            let one_line = self.box_kind(field) == BoxKind::Line;
            let words = if one_line && unseen.contains(['\n', '\r']) {
                format!(
                    "This cannot show the line breaks in \u{201c}{}\u{201d}. If you change it \
                     here, they become spaces.",
                    visible(unseen)
                )
            } else {
                format!(
                    "This holds something that does not show: \u{201c}{}\u{201d}.",
                    visible(unseen)
                )
            };
            notes.push(Self::line(
                format!("{dom}-unseen"),
                IconName::Info,
                None,
                words,
                Role::Note,
                cx,
            ));
        }
        notes
    }

    /// Text with chips in it, as a sentence with their names.
    fn said(&self, written: &str) -> String {
        use sovra_core::workflows::{Part, Piece};
        let names = self.names();
        super::written::read(written)
            .0
            .into_iter()
            .map(|part| match part {
                Part::Text(words) => words,
                Part::From(reference) => match names.chip(&reference) {
                    Piece::Words(words) | Piece::Chip { words, .. } => words,
                },
            })
            .collect()
    }

    // -----------------------------------------------------------------------
    // The card's own end
    // -----------------------------------------------------------------------

    /// **Remove** on the left and **More** on the right, under the fields.
    fn foot(&self, more: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let step = self.step_id().cloned();
        let words = if step.is_some() { "More" } else { "Limits" };
        // Carrying the card does the same, for who can.
        let moves = step.as_ref().filter(|_| more).map(|step| {
            let one = |id, icon, name: &str, to: &Option<(Slot, String)>| {
                let (step, slot) = (step.clone(), to.as_ref().map(|(slot, _)| slot.clone()));
                let name = match to {
                    Some((_, words)) => format!("{name}: {words}"),
                    None => format!("{name}. It cannot go further"),
                };
                design::quiet_icon_button(id, icon, name, cx)
                    .map(|button| design::resting(button, slot.is_none(), cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(slot) = slot.clone() {
                            cx.emit(StepEditorEvent::Move(step.clone(), slot));
                        }
                    }))
                    .map(design::in_sight)
            };
            [
                one(
                    "workflow-step-up",
                    IconName::ArrowUp,
                    "Move up",
                    &self.moves.up,
                ),
                one(
                    "workflow-step-down",
                    IconName::ArrowDown,
                    "Move down",
                    &self.moves.down,
                ),
            ]
        });
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(t.space.small)
            .child(
                // As wide as there is room for. A quiet button hangs over its
                // edges, so a row that is only as wide as the button is too
                // narrow for it, and its word would break.
                h_flex()
                    .flex_auto()
                    .min_w_0()
                    .items_center()
                    .child(match step {
                        Some(step) => {
                            Self::quiet("workflow-step-remove", IconName::Trash, "Remove", cx)
                                .accessibility_label("Take this step out of the workflow")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(StepEditorEvent::Remove(step.clone()));
                                }))
                                .map(design::in_sight)
                                .into_any_element()
                        }
                        None => div().into_any_element(),
                    })
                    .children(moves.into_iter().flatten()),
            )
            .child(
                design::quiet_button(
                    "workflow-step-more",
                    None,
                    words,
                    Some(if more {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    }),
                    cx,
                )
                .toggled(more)
                .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                    this.more = !more;
                    cx.notify();
                })))
                .map(design::in_sight),
            )
            .into_any_element()
    }

    /// The fields of what is shown. `None` when it is not in the workflow yet.
    fn fields(
        &mut self,
        more: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Fields> {
        let definition = self.definition.clone();
        match self.subject.clone()? {
            EditorSubject::Step(id) => {
                let step = definition.find(&id)?;
                let mut fields = self.step_fields(step, more, window, cx);
                if more {
                    fields.more.extend(self.name_and_note(step, window, cx));
                }
                Some(fields)
            }
            EditorSubject::When | EditorSubject::Limits => {
                Some(self.start_fields(more, window, cx))
            }
            EditorSubject::NewStep(_) => None,
        }
    }

    /// The keyboard goes to the first field of what was just opened, or to
    /// the card when there is nothing to type in it.
    fn give_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.wants_focus {
            return;
        }
        self.wants_focus = false;
        let first = self.first_box.clone();
        let focus = self.focus.clone();
        // What is drawn now can take the keyboard once it is there.
        cx.defer_in(window, move |_, window, cx| match first {
            Some(first) => first.take_keyboard(window, cx),
            None => focus.focus(window, cx),
        });
    }
}

impl Render for StepEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        self.first_box = None;
        let editor = v_flex()
            .id("workflow-step-editor")
            .test_support()
            .role(Role::Group)
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .min_w_0()
            .min_h_0();
        if matches!(self.subject, Some(EditorSubject::NewStep(_))) {
            let elsewhere = self.refused_elsewhere(cx);
            let leaving = self.leaving_question(cx);
            let list = self.chooser(window, cx);
            self.give_keyboard(window, cx);
            return editor
                .aria_label("Choose what the new step does")
                .children(leaving)
                .children(elsewhere)
                .child(list);
        }
        // Something that is said about a hidden field has to be seen.
        let more = self.more || self.more_has_words();
        let fields = self.fields(more, window, cx);
        // After the fields, which is where each box says what it holds.
        let leaving = self.leaving_question(cx);
        if leaving.is_none() && self.closing == Closing::Asking {
            // What was asked about has been saved, or typed back.
            self.stay();
        }
        let closing = (self.closing == Closing::Saving && self.sent.is_empty()).then(|| {
            Self::line(
                "workflow-step-closing".to_owned(),
                IconName::LoaderCircle,
                None,
                "Looking at the folder you chose\u{2026}".to_owned(),
                Role::Status,
                cx,
            )
        });
        let elsewhere = self.refused_elsewhere(cx);
        let Some(Fields { main, more: hidden }) = fields else {
            return editor
                .aria_label("Fields")
                .px(t.space.medium)
                .pb(t.space.medium)
                .children(elsewhere)
                .children(self.subject.is_some().then(|| {
                    Self::help(
                        "workflow-step-coming".to_owned(),
                        if self.adding.is_some() {
                            "Adding it\u{2026}"
                        } else {
                            "This step is no longer in the workflow."
                        },
                        cx,
                    )
                }));
        };
        self.give_keyboard(window, cx);
        let foot = self.foot(more, cx);
        editor
            .aria_label("Fields")
            .px(t.space.medium)
            .pt(t.space.hair)
            .pb(t.space.medium)
            .gap(t.board.fields_gap)
            .children(leaving)
            .children(closing)
            .children(elsewhere)
            .children(main)
            .when(more && !hidden.is_empty(), |editor| {
                editor.child(
                    v_flex()
                        .id("workflow-step-hidden")
                        .test_support()
                        .role(Role::Group)
                        .aria_label("More")
                        .w_full()
                        .min_w_0()
                        .pt(t.board.fields_gap)
                        .gap(t.board.fields_gap)
                        .border_t_1()
                        .border_color(t.board.line)
                        .children(hidden),
                )
            })
            .child(foot)
    }
}
