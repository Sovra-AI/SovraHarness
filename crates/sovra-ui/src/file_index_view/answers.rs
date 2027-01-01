//! Answers a person saved from their files: the list, one of them opened at its
//! wording, and a way to take it off the list again.

use super::*;
use crate::projects_view::parts::{self, Line, Told};
use gpui_kit::{AnyElement, ElementId, Role};
use sovra_core::file_index::{DatedAnswer, IndexEvent, PassageRef, passage_wording};

#[derive(Default)]
pub(super) struct AnswersView {
    open: Option<PassageRef>,
    /// "Remove" was pressed for the open answer, and not yet confirmed.
    asking: bool,
    /// Removal that was confirmed and not yet reported done.
    removing: Option<PassageRef>,
}

impl AnswersView {
    /// Returns what there is to say about what has just happened.
    pub(super) fn apply(
        &mut self,
        event: &IndexEvent,
        answers: &[DatedAnswer],
    ) -> Option<&'static str> {
        match event {
            IndexEvent::AnswerRemoved(reference) => {
                let mine = self
                    .removing
                    .take_if(|wanted| wanted == reference)
                    .is_some();
                if self.open.as_ref() == Some(reference) {
                    self.close();
                }
                mine.then_some("The saved answer is removed. The file it came from is untouched.")
            }
            IndexEvent::Error(_) => {
                self.removing = None;
                None
            }
            // A folder that is not used any more takes its saved answers with it.
            IndexEvent::Roots(_) => {
                if !answers
                    .iter()
                    .any(|answer| Some(answer.reference()) == self.open.as_ref())
                {
                    self.close();
                }
                None
            }
            _ => None,
        }
    }

    pub(super) fn close(&mut self) {
        self.open = None;
        self.asking = false;
    }
}

pub(super) fn opened(shell: &Shell) -> Option<&DatedAnswer> {
    let open = shell.file_index.answers.open.as_ref()?;
    shell
        .file_index
        .state
        .saved_answers
        .iter()
        .find(|answer| answer.reference() == open)
}

/// Keeps the wording of one part of a file. Saved ones say so.
pub(super) fn save(
    shell: &Shell,
    id: ElementId,
    reference: &PassageRef,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let saved = shell
        .file_index
        .state
        .saved_answers
        .iter()
        .any(|answer| answer.reference() == reference);
    let reference = reference.clone();
    design::in_sight(
        design::resting(
            design::calm_button(id, if saved { "Saved" } else { "Save this answer" }, cx)
                .tooltip("Keeps these words as they are now, also when the file changes"),
            saved,
            cx,
        )
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.index_command(IndexCommand::SaveAnswer(reference.clone()), cx);
        })),
    )
    .into_any_element()
}

/// The saved answers, newest first; nothing at all while there are none.
pub(super) fn list(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let state = &shell.file_index.state;
    if state.saved_answers.is_empty() && state.next_saved_before.is_none() {
        return None;
    }
    let zone = shell.state.local_zone_or_utc();
    let t = design::tokens(cx);
    let part = parts::part(
        "saved-answers",
        "saved-answers-title",
        "Saved answers",
        None,
        cx,
    )
    .children(
        state
            .saved_answers
            .iter()
            .enumerate()
            .map(|(index, answer)| {
                let reference = answer.reference().clone();
                let here = shell.file_index.answers.open.as_ref() == Some(&reference);
                let wording = words::beginning(passage_wording(answer.wording()));
                let from = format!(
                    "{}, read on {}",
                    words::file_name(answer.file()),
                    words::day(&zone, answer.read_on())
                );
                let line = parts::line(
                    ("saved-dated-answer", index),
                    format!("Saved answer: {wording} From {from}"),
                    Line {
                        icon: IconName::Bookmark,
                        state: parts::State::Fine,
                        name: wording.into(),
                        detail: from.clone().into(),
                        told: Some(Told {
                            id: ("saved-dated-answer-from", index).into(),
                            role: Role::Note,
                            words: from.into(),
                        }),
                    },
                    here,
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.open_saved_answer(reference.clone(), cx);
                }));
                parts::row(cx).child(design::in_sight(line))
            }),
    )
    .children(state.next_saved_before.map(|before| {
        h_flex().px(t.space.small).child(design::in_sight(
            design::text_button("older-saved-answers", "Show older answers", cx).on_click(
                cx.listener(move |shell, _, _, cx| {
                    shell.index_command(
                        IndexCommand::ListAnswers {
                            before: Some(before),
                        },
                        cx,
                    );
                }),
            ),
        ))
    }));
    Some(part.into_any_element())
}

impl Shell {
    pub(super) fn open_saved_answer(&mut self, reference: PassageRef, cx: &mut Context<Self>) {
        opened::arrive(self);
        browser::close(self);
        report::close(self);
        self.file_index.answers.close();
        self.file_index.answers.open = Some(reference);
        self.back_to_top_of(crate::knowledge_view::KnowledgePlace::Folders);
        cx.notify();
    }
}

/// One saved answer: its wording, where it is from, and when that was read.
pub(super) fn render(
    shell: &Shell,
    answer: &DatedAnswer,
    narrow: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let zone = shell.state.local_zone_or_utc();
    let view = &shell.file_index.answers;
    let wording = passage_wording(answer.wording()).to_owned();
    let back =
        bits::leave("close-saved-answer", narrow, cx).on_click(cx.listener(|shell, _, _, cx| {
            shell.file_index.answers.close();
            opened::leave(shell);
            cx.notify();
        }));
    let read = format!(
        "These are the words as they were on {}. A later change to the file does not change them here.",
        words::day(&zone, answer.read_on())
    );
    let panel = v_flex()
        .id("saved-answer")
        .test_support()
        .role(Role::Group)
        .aria_label(format!("Saved answer from {}", answer.file()))
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(parts::panel_head(
            back,
            "saved-answer-title",
            "Saved answer",
            Vec::new(),
            cx,
        ))
        .child(
            div()
                .id("saved-answer-text")
                .test_support()
                .role(Role::Note)
                .aria_label(wording.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(wording)),
        )
        .child(bits::note(
            "saved-answer-file",
            format!(
                "From {}, {}",
                answer.file(),
                words::lines(answer.start_line(), answer.end_line())
            ),
            Role::Note,
            cx,
        ))
        .child(bits::note("saved-answer-read", read, Role::Note, cx));
    if view.removing.as_ref() == Some(answer.reference()) {
        return panel
            .child(bits::progress("saved-answer-removing", "Removing…", cx))
            .into_any_element();
    }
    if !view.asking {
        return panel
            .child(design::in_sight(
                design::text_button("remove-saved-answer", "Remove this answer", cx)
                    .icon(IconName::Trash)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.file_index.answers.asking = true;
                        cx.notify();
                    })),
            ))
            .into_any_element();
    }
    let reference = answer.reference().clone();
    panel
        .child(bits::progress(
            "saved-answer-ask",
            "Remove this answer? Sovra forgets the saved words. The file itself is not touched, and a record you made from this answer keeps its own copy.",
            cx,
        ))
        .child(
            bits::presses(cx)
                .child(design::in_sight(
                    design::calm_button("confirm-remove-saved-answer", "Remove", cx)
                        .accessibility_label("Remove this answer")
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.file_index.answers.asking = false;
                            shell.file_index.answers.removing = Some(reference.clone());
                            shell.index_command(IndexCommand::RemoveAnswer(reference.clone()), cx);
                        })),
                ))
                .child(design::in_sight(
                    design::text_button("keep-saved-answer", "Keep it", cx).on_click(cx.listener(
                        |shell, _, _, cx| {
                            shell.file_index.answers.asking = false;
                            cx.notify();
                        },
                    )),
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Page, root, told};
    use super::*;
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;
    use sovra_core::file_index::IndexPassage;

    const WORDING: &str = "The allotment levy is forty-two dinars.";

    fn answer() -> DatedAnswer {
        DatedAnswer::save(&IndexPassage {
            reference: PassageRef {
                root_id: "chosen".into(),
                file_id: "file".into(),
                version_id: "version-read".into(),
                ordinal: 0,
            },
            path: "Letters/keeper-note.txt".into(),
            text: WORDING.into(),
            start_line: 3,
            end_line: 3,
            mime_type: "text/plain".into(),
            note: None,
            observed_at: 1_700_000_000,
            modified_at: None,
        })
        .unwrap()
    }

    fn removals(page: &Page) -> Vec<IndexCommand> {
        page.asked()
            .into_iter()
            .filter(|command| matches!(command, IndexCommand::RemoveAnswer(_)))
            .collect()
    }

    #[gpui_kit::test]
    fn a_saved_answer_opens_at_its_wording_and_goes_after_asking_once(cx: &mut TestAppContext) {
        for (area, scale) in [
            ((640., 420.), 100),
            ((2560., 1440.), 100),
            ((640., 420.), 200),
        ] {
            let page = Page::open(vec![root()], area, scale, cx);
            page.tell(IndexEvent::AnswerSaved(answer()), cx);
            page.press(("saved-dated-answer", 0usize), cx);
            page.see(cx, |window| {
                assert_eq!(
                    told(window, "saved-answer-text"),
                    (Role::Note, WORDING.into())
                );
                assert_eq!(
                    told(window, "saved-answer-file").1,
                    "From Letters/keeper-note.txt, line 3"
                );
            });
            page.press("remove-saved-answer", cx);
            page.see(cx, |window| {
                let (role, ask) = told(window, "saved-answer-ask");
                assert_eq!(role, Role::Status);
                assert!(ask.contains("The file itself is not touched"), "{ask}");
            });
            page.press("keep-saved-answer", cx);
            page.see(cx, |window| {
                assert!(window.try_find("saved-answer-ask").is_none());
                assert!(window.try_find("saved-answer-text").is_some());
            });
            page.press("remove-saved-answer", cx);
            assert_eq!(removals(&page), []);
            page.press("confirm-remove-saved-answer", cx);
            let reference = answer().reference().clone();
            assert_eq!(
                removals(&page),
                [IndexCommand::RemoveAnswer(reference.clone())]
            );
            page.see(cx, |window| {
                assert_eq!(told(window, "saved-answer-removing").0, Role::Status);
            });
            page.tell(IndexEvent::AnswerRemoved(reference), cx);
            page.see(cx, |window| {
                assert!(window.try_find("saved-answer").is_none());
                assert!(window.try_find(("saved-dated-answer", 0usize)).is_none());
                assert_eq!(
                    told(window, "index-said"),
                    (
                        Role::Status,
                        "The saved answer is removed. The file it came from is untouched.".into()
                    )
                );
            });
        }
    }

    #[gpui_kit::test]
    fn an_answer_that_could_not_be_removed_stays_and_says_why(cx: &mut TestAppContext) {
        let page = Page::open(vec![root()], (640., 420.), 100, cx);
        page.tell(IndexEvent::AnswerSaved(answer()), cx);
        page.press(("saved-dated-answer", 0usize), cx);
        page.press("remove-saved-answer", cx);
        page.press("confirm-remove-saved-answer", cx);
        page.tell(
            IndexEvent::Error("The answer could not be removed. Try again.".into()),
            cx,
        );
        page.see(cx, |window| {
            assert_eq!(told(window, "index-notice").0, Role::Alert);
            assert_eq!(told(window, "saved-answer-text").1, WORDING);
            assert!(window.try_find("saved-answer-removing").is_none());
            assert!(window.try_find("remove-saved-answer").is_some());
        });
    }

    #[gpui_kit::test]
    fn an_open_answer_goes_with_the_folder_it_came_from(cx: &mut TestAppContext) {
        let page = Page::open(vec![root()], (640., 420.), 100, cx);
        page.tell(IndexEvent::AnswerSaved(answer()), cx);
        page.press(("saved-dated-answer", 0usize), cx);
        page.tell(IndexEvent::Roots(vec![]), cx);
        page.see(cx, |window| {
            assert!(window.try_find("saved-answer").is_none());
            assert!(window.try_find("index-folder").is_some());
        });
    }
}
