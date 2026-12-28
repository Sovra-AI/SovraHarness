//! What is said around the board: over it, what has to be read before anything
//! else; under it, a change that waits for an answer; in front of it for a
//! moment, what just happened; and under **Run**, the one question asked before
//! something new runs.
//!
//! Everything else is on the cards and in the line under the workflow's name.

use std::collections::BTreeMap;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, MouseDownEvent,
    ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement, Styled as _,
    TestSupportExt as _, Window, div, relative,
};
use sovra_core::workflow_desk::{DeskCommand, NewToAgree, Proposal, TEST_RUN_WILL, WorkflowView};
use sovra_core::workflow_runs::{MadeFrom, RunWatch};
use sovra_core::workflows::{DefinitionHash, Outcome, StepId, TryEnd};

use super::run_view::Drawn;
use super::{Asking, BeforeRun, Keyboard, Refused, WorkflowPane};
use crate::design::{self, PopupSide, SovraStyled as _, TextRole, WidthClass};
use crate::workflow_panel::EditorSubject;
use crate::workflow_panel::apps::what_a_try_does;
use crate::workflow_panel::fixes::Fix;
use crate::workflow_panel::parts::{self, Sign, Tone};

/// The heading over the end of a test run, and the sign the reasons under it
/// take. Only one that did not work has something to put right: when nobody
/// answered, or a person said no or stopped it, the workflow did as it says.
const fn how_a_test_ended(end: TryEnd) -> (&'static str, Sign) {
    match end {
        TryEnd::Worked => ("The test run worked", Sign::WorthKnowing),
        TryEnd::DidNotWork => ("The test run did not work", Sign::ToFix),
        TryEnd::NobodyAnswered | TryEnd::SaidNo | TryEnd::Stopped => {
            ("The test run ended early", Sign::WorthKnowing)
        }
    }
}

/// The titles of what is asked under **Run**, and the word that says yes.
struct Question {
    title: String,
    lines: Vec<String>,
    /// The step in which all of a line can be read that is cut for its length,
    /// by the place of the line.
    whole_in: BTreeMap<usize, StepId>,
    /// Under the lines, in small words.
    places: Vec<String>,
    also: Option<String>,
    yes: &'static str,
    yes_name: &'static str,
}

impl Question {
    fn of_new(new: &NewToAgree, title: &str, yes: &'static str, yes_name: &'static str) -> Self {
        Self {
            title: title.to_owned(),
            lines: new.sentences.clone(),
            whole_in: new.whole_in.clone(),
            places: new.places.clone(),
            also: new.also().map(str::to_owned),
            yes,
            yes_name,
        }
    }
}

impl WorkflowPane {
    /// One thing that is said over the board.
    fn strip(
        id: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement + ParentElement + StatefulInteractiveElement + use<> {
        let t = design::tokens(cx);
        let b = &t.board;
        v_flex()
            .id(id)
            .test_support()
            .role(Role::Group)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small)
            .px(b.card_padding)
            .py(t.space.medium)
            .rounded(b.card_radius)
            .border_1()
            .border_color(b.line)
            .bg(b.surface)
    }

    /// Everything that is said over the board. `None` when there is nothing,
    /// and the board has all the room.
    pub(super) fn notices(&self, view: &WorkflowView, cx: &Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        // With whether it is why something was refused.
        let mut strips: Vec<(bool, AnyElement)> = Vec::new();
        strips.extend(self.problem.as_ref().map(|problem| {
            let strip = Self::strip("workflow-problem-strip", cx).child(parts::said(
                "workflow-problem",
                problem.clone(),
                Role::Alert,
                Tone::Plain,
                cx,
            ));
            (true, strip.into_any_element())
        }));
        strips.extend(self.refused_edit(cx).map(|strip| (true, strip)));
        strips.extend(self.run_lines(cx).map(|lines| {
            let strip = Self::strip("workflow-run-strip", cx).child(lines);
            (true, strip.into_any_element())
        }));
        strips.extend(self.cut_short(view, cx).map(|strip| (false, strip)));
        strips.extend(self.about_the_run(cx).map(|strip| (false, strip)));
        strips.extend(self.others_line(cx).map(|line| {
            let strip = Self::strip("workflow-others-strip", cx).child(line);
            (false, strip.into_any_element())
        }));
        if strips.is_empty() {
            return None;
        }
        if self.to_refusal.take()
            && let Some(at) = strips.iter().position(|(refusal, _)| *refusal)
        {
            self.scroll.scroll_to_item(at);
        }
        Some(
            div()
                .id("workflow-notices")
                .test_support()
                .role(Role::ScrollView)
                .aria_label("What to know about this workflow now")
                .w_full()
                .min_w_0()
                // Under a header of several rows, or a question, six tenths can be
                // more than what is left. The question goes first.
                .min_h(t.board.words_least)
                .flex_shrink(parts::SOONER)
                .max_h(relative(0.6))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_center()
                .gap(t.space.small)
                .px(t.space.medium)
                .pb(t.space.small)
                .children(strips.into_iter().map(|(_, strip)| {
                    div()
                        .w_full()
                        .max_w(t.layout.reading_width)
                        .min_w_0()
                        .flex_shrink_0()
                        .child(strip)
                }))
                .map(|area| design::follows_keyboard(&self.scroll, area))
                .into_any_element(),
        )
    }

    /// Why the last change was not made, when it was not made on the open card.
    fn refused_edit(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let refusal = self
            .refusal(cx)
            .filter(|_| self.refused == Refused::OverTheBoard)
            .filter(|refusal| refusal.new_to_agree.is_none())?;
        Some(
            Self::strip("workflow-refused-strip", cx)
                .children(refusal.reasons.iter().enumerate().map(|(at, reason)| {
                    parts::said(
                        ("workflow-refused", at),
                        reason.clone(),
                        Role::Alert,
                        Tone::Plain,
                        cx,
                    )
                }))
                .children(refusal.fix.as_ref().map(|fix| {
                    parts::words(
                        "workflow-refused-fix",
                        fix.clone(),
                        Role::Note,
                        TextRole::Body,
                        Tone::Quiet,
                        cx,
                    )
                }))
                .into_any_element(),
        )
    }

    /// Sovra's helper ended before the workflow was done.
    fn cut_short(&self, view: &WorkflowView, cx: &Context<Self>) -> Option<AnyElement> {
        let (says, carry_on) = self.ended_short(view, cx)?;
        let t = design::tokens(cx);
        Some(
            Self::strip("workflow-short-strip", cx)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex_basis(t.board.name_least)
                                .child(parts::said(
                                    "workflow-first-says",
                                    says,
                                    Role::Status,
                                    Tone::Plain,
                                    cx,
                                )),
                        )
                        .children(carry_on.then(|| self.carry_on_button(cx))),
                )
                .into_any_element(),
        )
    }

    /// What is to know about the run on the board that no card says: that it
    /// did not work, that Sovra no longer has the workflow it was made from,
    /// and how a test run went.
    fn about_the_run(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let runs = self.runs(cx)?;
        let watched = self.shown_in(runs)?;
        let mut said = Vec::new();
        if watched.trial && watched.in_progress {
            let looks_in = self.run_looks_in(runs);
            said.push(
                parts::words(
                    "workflow-run-simulated",
                    if looks_in.is_empty() {
                        "This is a test run. Nothing is changed and nothing is sent.".to_owned()
                    } else {
                        format!("This is a test run. {}", what_a_try_does(&looks_in))
                    },
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
                .into_any_element(),
            );
        }
        if !watched.in_progress
            && watched.trial_result.is_none()
            && watched.status != Outcome::Done.words()
        {
            said.push(
                parts::said(
                    "workflow-run-status",
                    watched.status.clone(),
                    Role::Status,
                    Tone::Plain,
                    cx,
                )
                .into_any_element(),
            );
        }
        for (id, words) in [
            ("workflow-run-damage", watched.damage.as_ref()),
            ("workflow-run-set-aside", watched.set_aside.as_ref()),
        ] {
            said.extend(words.map(|words| {
                parts::said(id, words.clone(), Role::Alert, Tone::Plain, cx).into_any_element()
            }));
        }
        if self.looking_at_the_past()
            && let Some(MadeFrom::NotKept { words }) = runs.made_from()
        {
            said.push(
                parts::said(
                    "workflow-run-not-kept",
                    words.clone(),
                    Role::Note,
                    Tone::Plain,
                    cx,
                )
                .into_any_element(),
            );
        }
        said.extend(Self::test_end(watched, cx));
        if said.is_empty() {
            return None;
        }
        Some(
            Self::strip("workflow-run-card", cx)
                .aria_label(if watched.trial {
                    "This test run"
                } else {
                    "This run"
                })
                .children(said)
                .into_any_element(),
        )
    }

    /// For a test run that has ended: whether it worked, why not, and what it
    /// did and did not check, in the core's own sentences.
    fn test_end(watched: &RunWatch, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut said = Vec::new();
        if let Some(result) = &watched.trial_result {
            let (words, sign) = how_a_test_ended(result.end());
            said.push(parts::heading("workflow-run-result", words, cx).into_any_element());
            // Why it ended early, and what to do to see the rest.
            said.extend(result.ended_early.as_ref().map(|early| {
                parts::words(
                    "workflow-run-ended-early",
                    early.words.clone(),
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
                .into_any_element()
            }));
            said.extend(result.problems.iter().enumerate().map(|(at, problem)| {
                parts::signed(("workflow-run-problem", at), sign, problem.clone(), cx)
                    .into_any_element()
            }));
        }
        said.extend(watched.trial_notes.iter().enumerate().map(|(at, note)| {
            parts::words(
                ("workflow-run-note", at),
                note.text.clone(),
                Role::ListItem,
                TextRole::Detail,
                Tone::Quiet,
                cx,
            )
            .into_any_element()
        }));
        said
    }

    /// Opens the first card something is left to do on. Without a step, that
    /// is the place for the first one.
    pub(super) fn go_to_what_is_left(&mut self, cx: &mut Context<Self>) {
        let fix = self.open_view(cx).and_then(|view| {
            // What only the person can know comes before what is wrong.
            let mut left: Vec<_> = view.report.errors().collect();
            left.sort_by_key(|finding| finding.kind != sovra_core::workflows::FindingKind::Blank);
            left.iter().find_map(|finding| {
                Fix::all(finding, &view.definition, &self.apps, self.clock())
                    .into_iter()
                    .find_map(|fix| match fix {
                        Fix::Open(subject) => Some(subject),
                        Fix::LookAgain { step, .. } | Fix::Connect { step, .. } => {
                            Some(EditorSubject::Step(step))
                        }
                        Fix::Rename
                        | Fix::MoreTime { .. }
                        | Fix::AddQuestion { .. }
                        | Fix::Allow { .. }
                        | Fix::UseAgain { .. } => None,
                    })
                    .or_else(|| {
                        let step = finding.step.clone()?;
                        Some(EditorSubject::Step(step))
                    })
            })
        });
        match fix {
            Some(subject) => self.go_to(subject, cx),
            // Each of them is listed there, with the way to put it right.
            None => self.open_sheet(super::Sheet::CanDo, cx),
        }
    }

    // -----------------------------------------------------------------------
    // Under the board
    // -----------------------------------------------------------------------

    /// The bar for a change that waits for a yes: one Sovra's helper made, or
    /// what a workflow that starts by itself would do newly.
    pub(super) fn waiting_change(
        &self,
        view: &WorkflowView,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.looking_at_the_past() || self.build_shown(cx).is_some() {
            return None;
        }
        if let Some(proposal) = view.proposals.first() {
            return Some(self.suggestion(proposal, view.proposals.len(), cx));
        }
        let new = view
            .new_to_agree
            .as_ref()
            .filter(|_| view.waits_to_go_live)?;
        let read = view.hash;
        let yes = design::action_button("workflow-make-live", "Make it live", cx)
            .accessibility_label("Make it live: it does this from now on when it starts by itself")
            .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                if event.click_count() == 1 {
                    pane.make_it_live(read, cx);
                }
            }));
        Some(self.bar(
            ("workflow-live-bar", "workflow-live-bar-words"),
            "Your changes are not live yet",
            new.sentences.clone(),
            (!new.places.is_empty()).then(|| new.places.join(", ")),
            None,
            yes,
            cx,
        ))
    }

    /// **Keep** and **Undo** for the change that is on the board.
    fn suggestion(&self, proposal: &Proposal, waiting: usize, cx: &Context<Self>) -> AnyElement {
        let id = proposal.id;
        // It stands on the board only while no card is open over it.
        let title = if matches!(self.drawn, Drawn::Suggested(_)) {
            "Sovra changed this. Keep it?"
        } else {
            "Sovra has a change for this. Close the card to see it"
        };
        let no = design::calm_button("workflow-proposal-decline", "Undo", cx)
            .accessibility_label("Undo this change")
            .on_click(cx.listener(move |pane, _, _, cx| {
                // A no changes nothing, whatever was read.
                pane.ask(
                    |workflow| DeskCommand::DeclineProposal {
                        id: workflow,
                        proposal: id,
                    },
                    cx,
                );
            }));
        let yes = design::action_button("workflow-proposal-accept", "Keep", cx)
            .accessibility_label("Keep this change")
            .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                if event.click_count() == 1 {
                    pane.accept(id, cx);
                }
            }));
        self.bar(
            ("workflow-proposal", "workflow-proposal-words"),
            title,
            proposal
                .widens
                .iter()
                .map(|more| more.words.clone())
                .collect(),
            (waiting > 1).then(|| format!("1 of {waiting}. The others come after this one.")),
            Some(no),
            yes,
            cx,
        )
    }

    /// What waits for a yes, with its answers always in sight: beside the words where the pane
    /// is wide, and else under them.
    #[expect(
        clippy::too_many_arguments,
        reason = "the words and the two answers of one bar"
    )]
    fn bar(
        &self,
        (id, words): (&'static str, &'static str),
        title: &'static str,
        lines: Vec<String>,
        under: Option<String>,
        no: Option<Button>,
        yes: Button,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let part = |what: &str| SharedString::from(format!("{id}-{what}"));
        let read = [title]
            .into_iter()
            .chain(lines.iter().map(String::as_str))
            .chain(under.as_deref())
            .collect::<Vec<_>>()
            .join("\n");
        let said = [design::announced(
            div()
                .id(part("title"))
                .test_support()
                .role(Role::Heading)
                .aria_label(title)
                .sovra_text(TextRole::Item, cx)
                .child(title),
        )
        .into_any_element()]
        .into_iter()
        .chain(lines.into_iter().enumerate().map(|(at, line)| {
            parts::words(
                part(&format!("line-{at}")),
                line,
                Role::ListItem,
                TextRole::Detail,
                Tone::Quiet,
                cx,
            )
            .into_any_element()
        }))
        .chain(under.map(|under| {
            parts::words(
                part("under"),
                under,
                Role::Note,
                TextRole::Caption,
                Tone::Quiet,
                cx,
            )
            .into_any_element()
        }))
        .collect();
        let yes = design::resting(yes, self.bar_read.waits(&read), cx);
        let said = Self::read_over_buttons(
            words,
            |pane| &mut pane.bar_read,
            &self.bar_read,
            &read,
            said,
            cx,
        );
        let answers = h_flex()
            .flex_shrink_0()
            .max_w_full()
            .flex_wrap()
            .justify_end()
            .gap(t.space.small)
            .children(no.map(design::in_sight))
            .child(design::in_sight(yes));
        let tight = self.is_tight();
        div()
            .w_full()
            .min_w_0()
            // It gives way before the card the change is about does, where there is room
            // for that card.
            .min_h_0()
            .when(!tight, |area| area.max_h(relative(0.5)))
            .flex()
            .flex_col()
            .px(t.space.medium)
            .pb(if tight { t.space.small } else { t.space.medium })
            .child(
                div()
                    .id(id)
                    .test_support()
                    .role(Role::Group)
                    .aria_label(title)
                    .w_full()
                    .max_w(t.layout.reading_width)
                    .mx_auto()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .gap(t.space.small)
                    .p(if tight { t.space.small } else { b.card_padding })
                    .rounded(b.menu_radius)
                    .border_1()
                    .border_color(b.accent_soft)
                    .bg(b.raise)
                    .shadow(b.popup_shadow.clone())
                    .map(|bar| {
                        if matches!(self.width_class, WidthClass::Compact) {
                            bar.flex_col().child(said).child(answers.w_full())
                        } else {
                            bar.items_stretch()
                                .child(said.flex_1())
                                .child(answers.self_center())
                        }
                    }),
            )
            .into_any_element()
    }

    /// What just happened, over the foot of the board.
    pub(super) fn said_now(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let said = self.happened.as_ref()?;
        let t = design::tokens(cx);
        let b = &t.board;
        let words = parts::shown(said.words.clone());
        let may_undo = said.undo && self.open_view(cx).is_some_and(|view| view.can_undo);
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(t.space.medium)
                .flex()
                .justify_center()
                .px(t.space.medium)
                .child(
                    h_flex()
                        .min_w_0()
                        .max_w_full()
                        .occlude()
                        .gap(t.space.small)
                        .pl(t.space.medium)
                        .pr(if may_undo {
                            t.space.compact
                        } else {
                            t.space.medium
                        })
                        .py(t.space.small)
                        .rounded(b.menu_radius)
                        .border_1()
                        .border_color(b.line)
                        .bg(b.raise)
                        .shadow(b.popup_shadow.clone())
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(cx.theme().foreground)
                        .child(design::announced(
                            div()
                                .id("workflow-happened")
                                .test_support()
                                .role(Role::Status)
                                .aria_label(words.clone())
                                .min_w_0()
                                .whitespace_normal()
                                .child(words),
                        ))
                        .children(may_undo.then(|| {
                            design::text_button("workflow-happened-undo", "Undo", cx)
                                .text_color(b.accent)
                                .on_click(cx.listener(|pane, _, _, cx| pane.undo(cx)))
                                .map(design::in_sight)
                        })),
                )
                .into_any_element(),
        )
    }

    // -----------------------------------------------------------------------
    // Under **Run**
    // -----------------------------------------------------------------------

    fn question(asking: &Asking, view: &WorkflowView) -> Question {
        match asking {
            Asking::Run {
                before: BeforeRun::NowToo(words),
                ..
            } => Question {
                title: words.clone(),
                lines: Vec::new(),
                whole_in: BTreeMap::new(),
                places: Vec::new(),
                also: None,
                yes: "Run it now",
                yes_name: "Run it now, and at its time as well",
            },
            Asking::Run {
                before: BeforeRun::New(new),
                ..
            } => Question::of_new(
                new,
                new.lead(),
                "Run it",
                "Run it: it may do this from now on",
            ),
            Asking::Switch { new, .. } => Question::of_new(
                new,
                new.lead_of_the_switch(),
                "Switch it on",
                "Switch it on: it may do this by itself from now on",
            ),
            Asking::TryReads { .. } => Question {
                title: TEST_RUN_WILL.to_owned(),
                lines: view.ask_before_try.clone(),
                whole_in: view.whole_before_try.clone(),
                // Its sentences have every folder in full.
                places: Vec::new(),
                also: None,
                yes: "Test run",
                yes_name: "Yes, start the test run",
            },
        }
    }

    fn say_yes(&mut self, read: DefinitionHash, cx: &mut Context<Self>) {
        match self.asking.take() {
            Some(asking) if asking.read() != read => self.look_again(cx),
            Some(Asking::Run { before, named, .. }) => {
                self.agree_and_run(read, &before, named, cx);
            }
            Some(Asking::Switch { .. }) => self.turn_on(read, true, cx),
            Some(Asking::TryReads { .. }) => self.let_try_read(read, cx),
            None => {}
        }
        cx.notify();
    }

    /// Leads from a line that is cut for its length to the card that has all of
    /// it. The question is put away for it, and comes again with the next press.
    fn read_all_of_it(at: usize, step: StepId, cx: &Context<Self>) -> impl IntoElement + use<> {
        // It is among the lines, so it starts where they do.
        design::text_button(("workflow-asking-whole", at), "Read all of it", cx)
            .accessibility_label("Read all of it in its step")
            .mx_0()
            .px_0()
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.asking = None;
                pane.go_to(EditorSubject::Step(step.clone()), cx);
                cx.notify();
            }))
            .map(design::in_sight)
    }

    /// The question under **Run**, in place of a page of settings.
    pub(super) fn asked_first(
        &self,
        view: &WorkflowView,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let asking = self.asking.as_ref()?;
        let read = asking.read();
        let Question {
            title,
            lines,
            whole_in,
            places,
            also,
            yes,
            yes_name,
        } = Self::question(asking, view);
        let t = design::tokens(cx);
        let b = &t.board;
        let rem = window.rem_size();
        let margin = b.popup_margin.to_pixels(rem);
        let (widest, tallest) = self.whole.get().map_or((Pixels::MAX, Pixels::MAX), |pane| {
            let around = margin * 2.;
            (pane.size.width - around, pane.size.height - around)
        });
        let mut said = vec![
            design::announced(
                div()
                    .id("workflow-asking-title")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .sovra_text(TextRole::Item, cx)
                    .text_color(cx.theme().foreground)
                    .child(title.clone()),
            )
            .into_any_element(),
        ];
        let mut all = vec![title.clone()];
        all.extend(lines.iter().cloned());
        said.extend(lines.into_iter().enumerate().map(|(at, line)| {
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    // The mark of a line, level with the middle of its
                    // first row of letters.
                    div()
                        .flex_shrink_0()
                        .mt(t.space.small)
                        .size(t.space.compact)
                        .rounded_full()
                        .bg(b.accent),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .child(parts::words(
                            ("workflow-asking-line", at),
                            line,
                            Role::ListItem,
                            TextRole::Body,
                            Tone::Plain,
                            cx,
                        ))
                        .children(
                            whole_in
                                .get(&at)
                                .map(|step| Self::read_all_of_it(at, step.clone(), cx)),
                        ),
                )
                .into_any_element()
        }));
        if !places.is_empty() {
            let places = format!("In full: {}", places.join(", "));
            all.push(places.clone());
            said.push(
                parts::words(
                    "workflow-asking-places",
                    places,
                    Role::Note,
                    TextRole::Caption,
                    Tone::Quiet,
                    cx,
                )
                .into_any_element(),
            );
        }
        if let Some(also) = also {
            all.push(also.clone());
            said.push(
                parts::words(
                    "workflow-asking-also",
                    also,
                    Role::Note,
                    TextRole::Detail,
                    Tone::Quiet,
                    cx,
                )
                .into_any_element(),
            );
        }
        let all = all.join("\n");
        let yes = design::action_button("workflow-asking-yes", yes, cx)
            .accessibility_label(yes_name)
            .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                // The second half of a double click on the button that asked
                // has read nothing.
                if event.click_count() == 1 {
                    pane.say_yes(read, cx);
                }
            }));
        let content = v_flex()
            .id("workflow-asking")
            .test_support()
            .role(Role::Dialog)
            .aria_label(title)
            .track_focus(&self.asking_focus)
            .tab_group()
            .occlude()
            .w(b.asking_width.to_pixels(window.rem_size()).min(widest))
            .max_h(tallest)
            .gap(t.space.small)
            .p(if self.is_tight() {
                t.space.small
            } else {
                t.space.medium
            })
            .rounded(b.picker_radius)
            .border_1()
            .border_color(b.line)
            .bg(b.raise)
            .shadow(b.popup_shadow.clone())
            .on_mouse_down_out(cx.listener(|pane, event: &MouseDownEvent, _, cx| {
                // The second press of a double click on Run is no answer.
                if event.click_count == 1 {
                    pane.asking = None;
                    cx.notify();
                }
            }))
            .child(Self::read_over_buttons(
                "workflow-asking-words",
                |pane| &mut pane.asking_read,
                &self.asking_read,
                &all,
                said,
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .flex_wrap()
                    .justify_end()
                    .gap(t.space.small)
                    .pt(t.space.compact)
                    .child(
                        design::calm_button("workflow-asking-no", "Not now", cx)
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.asking = None;
                                pane.keyboard = Some(Keyboard::Pane);
                                cx.notify();
                            }))
                            .map(design::in_sight),
                    )
                    .child(design::in_sight(design::resting(
                        yes,
                        self.asking_read.waits(&all),
                        cx,
                    ))),
            );
        Some(
            design::popup(
                &self.run_at,
                &self.whole,
                PopupSide::Right,
                t.space.small.to_pixels(rem),
                margin,
                content,
            )
            .into_any_element(),
        )
    }
}
