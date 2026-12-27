//! What opens inside the pane in place of the picture and the list: the card
//! of what a workflow can do, its kept versions, and the questions asked
//! before something that matters (deleting, restoring, and using a version
//! that can do more). A step is opened in the step editor (`editing.rs`).
//!
//! Every sheet has a heading and **Close**, takes the keyboard when it opens,
//! and closes with Escape.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Sizable as _, button::ButtonVariants, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};
use sovra_core::workflow_desk::{DeskCommand, VersionRow, WorkflowView};
use sovra_core::workflows::{
    CanDoCard, Definition, DefinitionHash, Finding, FindingKind, Severity,
};

use super::{Sheet, WorkflowPane};
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::workflow_panel::EditorSubject;
use crate::workflow_panel::fixes::{Clock, Fix, asks_the_app, the_question};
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

impl WorkflowPane {
    /// The sheet that is open. Call only while one is.
    pub(super) fn sheet(&self, view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        match &self.sheet {
            Sheet::None => div().into_any_element(),
            Sheet::CanDo => {
                self.frame("workflow-card", "What this can do", self.card(view, cx), cx)
            }
            Sheet::Versions { restore } => self.frame(
                "workflow-versions-sheet",
                "Versions",
                self.versions(view, *restore, cx),
                cx,
            ),
            Sheet::Delete { sure } => self.frame(
                "workflow-delete-sheet",
                "Delete this workflow?",
                Self::delete(view, &self.called(view, cx), *sure, cx),
                cx,
            ),
            Sheet::UseVersion { read } => self.frame(
                "workflow-use-sheet",
                match view.in_use_reads {
                    Some(Err(_)) => "Read what this can do before you use it",
                    Some(Ok(_)) | None => "This version can do more than the one in use",
                },
                self.use_version(view, *read, cx),
                cx,
            ),
            Sheet::HelperBuilt { read } => self.frame(
                "workflow-first-sheet",
                "Turn it on?",
                self.helper_built(view, *read, cx),
                cx,
            ),
            Sheet::TryReads { read } => self.frame(
                "workflow-try-sheet",
                if view.ask_before_try.len() == 1 {
                    "May a try read this folder?"
                } else {
                    "May a try read these folders?"
                },
                Self::try_reads(view, *read, cx),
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
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx)))
                            .map(design::in_sight),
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
    fn card(&self, view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        let being_built = self.is_being_built();
        let t = design::tokens(cx);
        let mut card = v_flex().w_full().min_w_0().gap(t.space.small);
        // The four headings are written here and nowhere else, and each entry
        // is one line under its own. An entry can hold a question's own
        // words, so what it says never decides how it is drawn.
        let CanDoCard {
            reads,
            changes,
            sends,
            asks,
        } = &view.card;
        for (part, (heading, entries, none)) in [
            ("It reads", reads, "Nothing"),
            ("It can change", changes, "Nothing"),
            ("It can send to", sends, "Nowhere"),
            ("It will ask", asks, "Never"),
        ]
        .into_iter()
        .enumerate()
        {
            let part = part + 1;
            card = card.child(parts::words(
                ("workflow-card-part", part),
                heading,
                Role::Heading,
                TextRole::Body,
                Tone::Quiet,
                cx,
            ));
            let nothing = [none.to_owned()];
            let entries = if entries.is_empty() {
                &nothing[..]
            } else {
                entries
            };
            for (item, entry) in entries.iter().enumerate() {
                card = card.child(div().pl(t.space.medium).child(parts::words(
                    named(format!("workflow-card-line-{part}-{item}")),
                    entry.clone(),
                    Role::ListItem,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )));
            }
        }
        card = card.child(parts::heading(
            "workflow-card-errors-title",
            "Before it can be turned on",
            cx,
        ));
        let mut errors = view
            .report
            .errors()
            .filter(|finding| !(being_built && finding.kind == FindingKind::NoSteps))
            .peekable();
        if errors.peek().is_none() {
            card = card.child(parts::words(
                "workflow-card-no-errors",
                if being_built {
                    "Sovra's helper is still building it."
                } else {
                    "Nothing in the workflow stops it being turned on."
                },
                Role::Note,
                TextRole::Body,
                Tone::Plain,
                cx,
            ));
        }
        for (at, finding) in errors.enumerate() {
            card = card
                .child(parts::signed(
                    ("workflow-card-error", at),
                    sign_of(finding),
                    finding.message.clone(),
                    cx,
                ))
                .children(self.ways_to_fix(
                    &format!("workflow-card-error-go-{at}"),
                    finding,
                    &view.definition,
                    false,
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
            card = card
                .child(parts::signed(
                    ("workflow-card-warning", at),
                    Sign::WorthKnowing,
                    finding.message.clone(),
                    cx,
                ))
                .children(self.ways_to_fix(
                    &format!("workflow-card-warning-go-{at}"),
                    finding,
                    &view.definition,
                    false,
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
    /// The first of them stands out when it is what the workflow needs next.
    pub(super) fn ways_to_fix(
        &self,
        id: &str,
        finding: &Finding,
        definition: &Definition,
        stands_out: bool,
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
                    let words = fix.words(definition);
                    wrapping_button(named(format!("{id}-{at}")), IconName::ArrowRight, words, cx)
                        .when(stands_out && at == 0, ButtonVariants::primary)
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
                                }))
                                .map(design::in_sight),
                        )
                        .child(
                            design::button("workflow-restore-no", "Not now", cx)
                                .on_click(cx.listener(|pane, _, _, cx| {
                                    pane.sheet = Sheet::Versions { restore: None };
                                    cx.notify();
                                }))
                                .map(design::in_sight),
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
                        }))
                        .map(design::in_sight),
                ),
            )
            .into_any_element()
    }

    /// Delete asks twice, and a workflow that is on is turned off first.
    fn delete(view: &WorkflowView, title: &str, sure: bool, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let keep = design::button("workflow-delete-no", "Keep it", cx)
            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx)))
            .map(design::in_sight);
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
                        design::button("workflow-delete-turn-off", "Turn it off", cx)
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

    /// What this version can do that the one in use cannot, shown before it
    /// is put into use, and asked once.
    fn use_version(
        &self,
        view: &WorkflowView,
        read: DefinitionHash,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        // What the version in use can do is not known, so there is no list of
        // what is more: the person reads all of it.
        let unknown = match &view.in_use_reads {
            Some(Err(why)) => Some(why.clone()),
            Some(Ok(_)) | None => None,
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .children(unknown.map(|why| {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(parts::said(
                        "workflow-use-why",
                        why,
                        Role::Note,
                        Tone::Plain,
                        cx,
                    ))
                    .child(self.card(view, cx))
            }))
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
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.turn_on(read, true, cx);
                            }))
                            .map(design::in_sight),
                    )
                    .child(
                        design::button("workflow-use-no", "Not now", cx)
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx)))
                            .map(design::in_sight),
                    ),
            )
            .into_any_element()
    }

    /// Sovra's helper built parts of this workflow and it has never been on.
    /// Nobody was asked about those changes one by one, so everything the
    /// workflow can do is shown before the first turn-on, and asked once.
    fn helper_built(
        &self,
        view: &WorkflowView,
        read: DefinitionHash,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(parts::said(
                "workflow-first-why",
                "Sovra's helper built parts of this. Read what it can do once it is on:",
                Role::Note,
                Tone::Plain,
                cx,
            ))
            .child(self.card(view, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("workflow-first-yes", "Turn it on", cx)
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.turn_on(read, true, cx);
                            }))
                            .map(design::in_sight),
                    )
                    .child(
                        design::button("workflow-first-no", "Not now", cx)
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx)))
                            .map(design::in_sight),
                    ),
            )
            .into_any_element()
    }

    /// Before the first try: the folders Sovra's helper chose, each in full,
    /// what a try does there, and one yes for all of them.
    fn try_reads(view: &WorkflowView, read: DefinitionHash, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let one = view.ask_before_try.len() == 1;
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(parts::said(
                "workflow-try-why",
                if one {
                    "Sovra's helper chose this folder. You have not been asked about it yet."
                } else {
                    "Sovra's helper chose these folders. You have not been asked about them yet."
                },
                Role::Note,
                Tone::Plain,
                cx,
            ))
            .child(
                v_flex()
                    .id("workflow-try-folders")
                    .test_support()
                    .role(Role::List)
                    .aria_label("What a try would read")
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .pl(t.space.medium)
                    .children(view.ask_before_try.iter().enumerate().map(|(at, folder)| {
                        parts::words(
                            ("workflow-try-folder", at),
                            parts::shown(folder.clone()),
                            Role::ListItem,
                            TextRole::Body,
                            Tone::Plain,
                            cx,
                        )
                    })),
            )
            .child(parts::said(
                "workflow-try-does",
                "A try reads there to show you what each step would do. It changes nothing and \
                 sends nothing. For another folder, press Not now and choose it in its step.",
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
                        design::primary_button("workflow-try-yes", "Try it", cx)
                            .accessibility_label(if one {
                                "Try it, and let it read this folder"
                            } else {
                                "Try it, and let it read these folders"
                            })
                            .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                                // The second half of a double click on the
                                // button that asked has read nothing.
                                if event.click_count() == 1 {
                                    pane.let_try_read(read, cx);
                                }
                            }))
                            .map(design::in_sight),
                    )
                    .child(
                        design::button("workflow-try-no", "Not now", cx)
                            .on_click(cx.listener(|pane, _, _, cx| pane.close_sheet(cx)))
                            .map(design::in_sight),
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
