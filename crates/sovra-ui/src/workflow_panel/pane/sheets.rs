//! What **⋯** opens in the board's place: what a workflow is allowed to do, its
//! past runs (`past_runs.rs`), its kept versions, and the question before it is
//! deleted.
//!
//! Every sheet has a heading and a way back, takes the keyboard when it opens,
//! and closes with Escape.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};
use sovra_core::workflow_desk::{DeskCommand, VersionRow, WorkflowView};
use sovra_core::workflows::{CanDoCard, Definition, Finding, FindingKind, Hue, Severity};

use super::{Sheet, WorkflowPane};
use crate::design::{self, SovraStyled as _, TextRole};
use crate::workflow_panel::EditorSubject;
use crate::workflow_panel::fixes::{Clock, Fix, asks_the_app, the_question};
use crate::workflow_panel::look::{self, Face, TileSize};
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::step_words::wrapping_button;
use crate::workflow_panel::words;

/// The sign a finding is shown with.
const fn sign_of(finding: &Finding) -> Sign {
    match (finding.severity, finding.kind) {
        (Severity::Warning, _) => Sign::WorthKnowing,
        (Severity::Error, FindingKind::Blank) => Sign::ToFillIn,
        (Severity::Error, _) => Sign::ToFix,
    }
}

fn named(name: String) -> ElementId {
    ElementId::Name(SharedString::from(name))
}

/// The place of a row in a list on a sheet, with a hairline between it and the
/// one above.
pub(super) fn parted(from_the_one_above: bool, cx: &App) -> Div {
    div().w_full().min_w_0().when(from_the_one_above, |row| {
        row.border_t_1().border_color(design::tokens(cx).board.line)
    })
}

/// A row that opens something: the whole of it is the button.
pub(super) fn sheet_row(id: impl Into<ElementId>, cx: &App) -> Button {
    let t = design::tokens(cx);
    design::button(id, "", cx)
        .ghost()
        .w_full()
        .h_auto()
        .rounded(t.board.action_radius)
        .px(t.space.small)
        .py(t.space.medium)
        .items_start()
        .justify_start()
        .whitespace_normal()
}

/// What stands in such a row: its sign, its title, and a quieter line.
pub(super) fn sheet_line(
    sign: impl IntoElement,
    title: SharedString,
    about: SharedString,
    cx: &App,
) -> Div {
    let t = design::tokens(cx);
    h_flex()
        .flex_1()
        .min_w_0()
        .items_start()
        .gap(t.space.medium)
        .child(sign)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_left()
                        .whitespace_normal()
                        .sovra_text(TextRole::Item, cx)
                        .text_color(cx.theme().foreground)
                        .child(title),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_left()
                        .whitespace_normal()
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(t.text_secondary)
                        .child(about),
                ),
        )
}

impl WorkflowPane {
    /// The sheet that is open. Call only while one is.
    pub(super) fn sheet(&self, view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        match &self.sheet {
            Sheet::None => div().into_any_element(),
            Sheet::CanDo => self.frame(
                "workflow-card",
                "What it is allowed to do",
                self.card(view, cx),
                cx,
            ),
            Sheet::PastRuns => {
                self.frame("workflow-runs-sheet", "Past runs", self.past_runs(cx), cx)
            }
            Sheet::Versions { restore } => self.frame(
                "workflow-versions-sheet",
                "Earlier versions",
                self.versions(view, *restore, cx),
                cx,
            ),
            Sheet::Delete { sure } => self.frame(
                "workflow-delete-sheet",
                "Delete this workflow?",
                Self::delete(view, &self.called(view, cx), *sure, cx),
                cx,
            ),
        }
    }

    /// The outside of every sheet: the way back, its heading, and the keyboard.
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
            .max_w(t.layout.reading_width)
            .mx_auto()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.medium)
            .px(t.space.medium)
            .pt(t.space.small)
            .pb(t.space.large)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.compact)
                    .child(
                        design::quiet_icon_button(
                            "workflow-sheet-close",
                            IconName::ArrowLeft,
                            "Back to the workflow",
                            cx,
                        )
                        .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx)))
                        .map(design::in_sight),
                    )
                    .child(parts::heading("workflow-sheet-title", title, cx).flex_1()),
            )
            .child(v_flex().w_full().min_w_0().gap(t.space.small).child(body))
            .into_any_element()
    }

    /// What the workflow reads, changes and sends, and when it asks, in the
    /// card's own words; then what stops it being turned on, and what is
    /// worth knowing. None of the sentences is written here.
    fn card(&self, view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        let being_built = self.is_being_built();
        let t = design::tokens(cx);
        let mut card = v_flex().w_full().min_w_0();
        // The four headings are written here and nowhere else, and each entry
        // is one line under its own. An entry can hold a question's own
        // words, so what it says never decides how it is drawn.
        let CanDoCard {
            reads,
            changes,
            sends,
            asks,
        } = &view.card;
        for (part, (heading, entries, none, icon, hue)) in [
            ("It reads", reads, "Nothing", IconName::Eye, Hue::File),
            (
                "It can change",
                changes,
                "Nothing",
                IconName::Pencil,
                Hue::Talk,
            ),
            ("It can send to", sends, "Nowhere", IconName::Send, Hue::App),
            (
                "It will ask",
                asks,
                "Never",
                IconName::MessageCircleQuestionMark,
                Hue::Ask,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let part = part + 1;
            let nothing = [none.to_owned()];
            let tone = if entries.is_empty() {
                Tone::Quiet
            } else {
                Tone::Plain
            };
            let entries = if entries.is_empty() {
                &nothing[..]
            } else {
                entries
            };
            let lines = entries.iter().enumerate().map(|(item, entry)| {
                parts::words(
                    named(format!("workflow-card-line-{part}-{item}")),
                    entry.clone(),
                    Role::ListItem,
                    TextRole::Body,
                    tone,
                    cx,
                )
            });
            card = card.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.medium)
                    .px(t.space.small)
                    .py(t.space.medium)
                    .when(part > 1, |row| row.border_t_1().border_color(t.board.line))
                    .child(look::tile(&Face::Icon(icon), hue, TileSize::Small, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(t.space.hair)
                            .child(parts::words(
                                ("workflow-card-part", part),
                                heading,
                                Role::Heading,
                                TextRole::Detail,
                                Tone::Quiet,
                                cx,
                            ))
                            .children(lines),
                    ),
            );
        }
        let mut errors = view
            .report
            .errors()
            .filter(|finding| !(being_built && finding.kind == FindingKind::NoSteps))
            .peekable();
        // Where nothing stops it, there is nothing to say.
        if errors.peek().is_some() {
            card = card.child(
                parts::heading("workflow-card-errors-title", "Before it can run", cx)
                    .pt(t.space.large)
                    .pb(t.space.small),
            );
        }
        for (at, finding) in errors.enumerate() {
            card = card
                .child(
                    parts::signed(
                        ("workflow-card-error", at),
                        sign_of(finding),
                        finding.message.clone(),
                        cx,
                    )
                    .py(t.space.compact),
                )
                .children(self.ways_to_fix(
                    &format!("workflow-card-error-go-{at}"),
                    finding,
                    &view.definition,
                    cx,
                ));
        }
        let mut warnings = view.report.warnings().peekable();
        if warnings.peek().is_some() {
            card = card.child(
                parts::heading("workflow-card-warnings-title", "Worth knowing", cx)
                    .pt(t.space.large)
                    .pb(t.space.small),
            );
        }
        for (at, finding) in warnings.enumerate() {
            card = card
                .child(
                    parts::signed(
                        ("workflow-card-warning", at),
                        Sign::WorthKnowing,
                        finding.message.clone(),
                        cx,
                    )
                    .py(t.space.compact),
                )
                .children(self.ways_to_fix(
                    &format!("workflow-card-warning-go-{at}"),
                    finding,
                    &view.definition,
                    cx,
                ));
        }
        card.into_any_element()
    }

    /// Opens the part of the pane something is put right in.
    pub(super) fn put_right(&mut self, fix: Fix, window: &mut Window, cx: &mut Context<Self>) {
        match fix {
            Fix::Open(subject) => self.go_to(subject, cx),
            Fix::Rename => {
                self.sheet = Sheet::None;
                self.begin_rename(window, cx);
            }
            Fix::MoreTime { step, .. } => {
                let clock = self.clock();
                let edits = self.open_view(cx).and_then(|view| {
                    view.definition
                        .give_time_to_reach(&step, clock.now, clock.zone)
                });
                if let Some(edits) = edits {
                    self.edit(edits, false, cx);
                }
            }
            Fix::AddQuestion { step } => {
                let made = self
                    .open_view(cx)
                    .map(|view| the_question(&view.definition, &self.apps, &step));
                match made {
                    Some(Ok(edits)) => self.edit(edits, false, cx),
                    Some(Err(Some(place))) => self.go_to(place, cx),
                    Some(Err(None)) | None => {}
                }
            }
            Fix::Allow { .. } | Fix::UseAgain { .. } => {
                if let Some(command) = asks_the_app(&fix, &self.apps) {
                    self.ask_app(command, cx);
                }
            }
            Fix::LookAgain { step, .. } => self.go_to(EditorSubject::Step(step), cx),
            Fix::Connect { step, app } => {
                self.go_to(EditorSubject::Step(step), cx);
                self.editor.update(cx, |editor, cx| editor.connect(app, cx));
            }
        }
    }

    /// The time it is, on the person's own clock.
    pub(super) fn clock(&self) -> Clock<'_> {
        Clock {
            now: crate::shell::wall_time(),
            zone: &self.zone,
        }
    }

    /// The buttons under a finding that open the parts it can be put right in.
    pub(super) fn ways_to_fix(
        &self,
        id: &str,
        finding: &Finding,
        definition: &Definition,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let ways = Fix::all(finding, definition, &self.apps, self.clock());
        if ways.is_empty() {
            return None;
        }
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .children(ways.into_iter().enumerate().map(|(at, fix)| {
                    let words = fix.words();
                    wrapping_button(named(format!("{id}-{at}")), IconName::ArrowRight, words, cx)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.put_right(fix.clone(), window, cx);
                        }))
                        .map(design::in_sight)
                }))
                .into_any_element(),
        )
    }

    fn versions(
        &self,
        view: &WorkflowView,
        restore: Option<u32>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut list = v_flex().w_full().min_w_0().child(
            h_flex()
                .w_full()
                .min_w_0()
                .px(t.space.small)
                .pb(t.space.small)
                .child(
                    design::calm_button("workflow-keep", "Keep it as it is now", cx)
                        .accessibility_label("Keep the workflow as it is now as a version")
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.ask(|id| DeskCommand::KeepVersion { id }, cx);
                        }))
                        .map(design::in_sight),
                ),
        );
        if view.versions.is_empty() {
            list = list.child(parts::words(
                "workflow-versions-none",
                "No version is kept yet. One is kept each time you run the workflow after a \
                 change, and when you press the button here.",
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
        let restores = (!same && !asking).then(|| {
            design::calm_button(("workflow-version-restore", at), "Bring it back", cx)
                .accessibility_label(format!("Bring {title} back"))
                .flex_shrink_0()
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.sheet = Sheet::Versions {
                        restore: Some(version),
                    };
                    cx.notify();
                }))
                .map(design::in_sight)
        });
        let about =
            v_flex()
                .flex_1()
                .min_w_0()
                .flex_basis(t.board.name_least)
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
                                .sovra_text(TextRole::Item, cx)
                                .child(title.clone()),
                        )
                        .children(same.then(|| {
                            parts::tag(("workflow-version-same", at), "As it is now", true, cx)
                        }))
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
                    TextRole::Detail,
                    Tone::Quiet,
                    cx,
                ));
        let mut entry = v_flex()
            .id(("workflow-version", at))
            .test_support()
            .role(Role::Group)
            .aria_label(format!("{title}, kept {when}"))
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.medium)
            .when(at > 0, |entry| {
                entry.border_t_1().border_color(t.board.line)
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_start()
                    .gap(t.space.small)
                    .child(about)
                    .children(restores),
            );
        if !row.widened.is_empty() {
            entry = entry.child(
                parts::words(
                    ("workflow-version-widened-title", at),
                    "What it could do that the version before could not:",
                    Role::Note,
                    TextRole::Detail,
                    Tone::Quiet,
                    cx,
                )
                .pt(t.space.compact),
            );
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
                        "Bring {title} back? The workflow as it is now is kept as a version \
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
                            design::action_button("workflow-restore-yes", "Bring it back", cx)
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    pane.sheet = Sheet::Versions { restore: None };
                                    pane.ask(|id| DeskCommand::RestoreVersion { id, version }, cx);
                                }))
                                .map(design::in_sight),
                        )
                        .child(
                            design::calm_button("workflow-restore-no", "Not now", cx)
                                .on_click(cx.listener(|pane, _, _, cx| {
                                    pane.sheet = Sheet::Versions { restore: None };
                                    cx.notify();
                                }))
                                .map(design::in_sight),
                        ),
                )
                .into_any_element();
        }
        entry.into_any_element()
    }

    /// Delete asks twice, and a workflow that is on is turned off first.
    fn delete(view: &WorkflowView, title: &str, sure: bool, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let keep = design::calm_button("workflow-delete-no", "Keep it", cx)
            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx)))
            .map(design::in_sight);
        let row = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        let sheet = v_flex().w_full().min_w_0().gap(t.space.small);
        if view.on {
            return sheet
                .child(parts::said(
                    "workflow-delete-on",
                    format!(
                        "“{title}” starts by itself. Switch that off first, so that nothing is \
                         deleted while it is in use."
                    ),
                    Role::Note,
                    Tone::Plain,
                    cx,
                ))
                .child(
                    row.child(
                        design::button("workflow-delete-turn-off", "Switch it off", cx)
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.turn_off(cx);
                            }))
                            .map(design::in_sight),
                    )
                    .child(keep),
                )
                .into_any_element();
        }
        // The first yes only asks again. The second question has its yes in
        // another place ([`parts::keep_or_delete`]), and the keyboard goes to
        // the question and to neither answer.
        let (id, asked, answers) = if sure {
            (
                "workflow-delete-sure",
                format!(
                    "Are you sure? Sovra has no way to bring “{title}” back once it is deleted."
                ),
                row.children(parts::keep_or_delete(
                    "workflow-delete-no",
                    "workflow-delete-yes",
                    None,
                    cx.listener(|pane, _, _, cx| pane.close_sheet(cx)),
                    cx.listener(|pane, _, _, cx| pane.delete_now(cx)),
                    cx,
                )),
            )
        } else {
            let ask_again = design::button("workflow-delete-first", "Delete", cx)
                .danger()
                .on_click(cx.listener(|pane, _, _, cx| {
                    pane.sheet = Sheet::Delete { sure: true };
                    pane.keyboard = Some(super::Keyboard::Sheet);
                    cx.notify();
                }))
                .map(design::in_sight);
            (
                "workflow-delete-ask",
                words::what_goes(title),
                row.child(ask_again).child(keep),
            )
        };
        sheet
            .child(parts::said(id, asked, Role::Note, Tone::Plain, cx))
            // At both questions: what the person need not fear for.
            .child(parts::said(
                "workflow-delete-stays",
                words::WHAT_STAYS,
                Role::Note,
                Tone::Plain,
                cx,
            ))
            .child(answers)
            .into_any_element()
    }
}
