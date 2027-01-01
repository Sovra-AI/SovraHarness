//! What was learned lately: how much was read, what came of each message, and
//! the way to try again what could not be read.

use super::*;
use list::details;

fn messages(count: usize) -> String {
    if count == 1 {
        "1 message".into()
    } else {
        format!("{count} messages")
    }
}

impl MemoryView {
    /// What its line on the page says: what needs a person first.
    pub(super) fn lately_words(&self) -> (String, State) {
        let Some(overview) = &self.list.page.overview else {
            return (String::new(), State::Fine);
        };
        let reading = overview.waiting + overview.working;
        if overview.failed > 0 {
            (
                format!("{} not read", messages(overview.failed)),
                State::Failed,
            )
        } else if reading > 0 {
            (format!("Reading {}", messages(reading)), State::Fine)
        } else if let Some(last) = overview.last_saved_at {
            (format!("Last one saved {}", self.when(last)), State::Fine)
        } else {
            (String::new(), State::Fine)
        }
    }

    pub(super) fn learned_lately(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let mut page = v_flex()
            .id("memory-profile")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::caption(
                "memory-lately-what",
                "Sovra reads what you write in a chat once, and saves what is useful to remember. Often there is nothing new in it.",
                cx,
            ));
        if let Some(result) = &self.capture.result {
            page = page.child(Self::status_line(
                "memory-capture-result",
                result.clone(),
                cx,
            ));
        }
        if let Some(error) = &self.list.error {
            page = page.child(parts::problem(
                "memory-lately-error",
                format!("This could not be looked up. {}", plain_reason(error)),
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-lately-again", "Try again", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.refresh(cx))),
                    )
                    .into_any_element(),
                ),
                cx,
            ));
        }
        let Some(overview) = &self.list.page.overview else {
            return page.when(self.list.loading, |page| {
                page.child(Self::status_line(
                    "memory-lately-loading",
                    "Looking up what was read lately…",
                    cx,
                ))
            });
        };
        let reading = overview.waiting + overview.working;
        page = page
            .children(self.trouble(overview.failed, cx))
            .children(self.said_at(Spot::Lately, cx))
            .child(
                v_flex()
                    .id("memory-totals")
                    .test_support()
                    .role(Role::Group)
                    .aria_label("How much was learned")
                    .w_full()
                    .min_w_0()
                    .gap(t.space.hair)
                    .child(Self::status_line(
                        "memory-total-current",
                        format!("{} saved", details(overview.current)),
                        cx,
                    ))
                    .child(Self::status_line(
                        "memory-total-pending",
                        if reading == 0 {
                            "No message is waiting to be read".to_owned()
                        } else {
                            format!("{} waiting to be read, or being read", messages(reading))
                        },
                        cx,
                    ))
                    .when(overview.failed > 0, |totals| {
                        totals.child(Self::status_line(
                            "memory-total-failed",
                            format!("{} could not be read", messages(overview.failed)),
                            cx,
                        ))
                    }),
            );
        if overview.recent_activity.is_empty() {
            return page.child(parts::quiet(
                "memory-activity-none",
                "No message was read yet.",
                None,
                cx,
            ));
        }
        page.child(
            parts::part(
                "memory-activity",
                "memory-activity-title",
                "The last messages that were read",
                None,
                cx,
            )
            .children(
                overview
                    .recent_activity
                    .iter()
                    .enumerate()
                    .map(|(index, item)| self.activity_line(index, item, cx)),
            ),
        )
    }

    /// Messages that could not be read, and trying them again. Where that
    /// cannot help, it says what has to be done first.
    fn trouble(&self, failed: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        if failed == 0 {
            return None;
        }
        let t = design::tokens(cx);
        let count = messages(failed);
        let (them, were) = if failed == 1 {
            ("it", "was")
        } else {
            ("them", "were")
        };
        let trying = self.changes.loading && self.sent == Some(Sent::Retry);
        let (words, press) = if !self.remembering(cx) {
            (
                format!(
                    "{count} could not be read, and nothing {were} lost. To try {them} again, first switch on “Remember things from my chats”."
                ),
                None,
            )
        } else if self.status == MemoryStatus::WaitingForModel {
            (
                format!(
                    "{count} could not be read, and nothing {were} lost. To try {them} again, first choose the AI that reads your chats."
                ),
                Some(
                    Self::quiet_press("memory-lately-models", "Choose an AI", cx)
                        .on_click(cx.listener(|view, _, _, cx| view.show_models(cx))),
                ),
            )
        } else {
            (
                format!(
                    "{count} could not be read, and nothing {were} lost. If it happens again, choose another AI in Models."
                ),
                Some(
                    Self::quiet_press("memory-retry-models", "Open Models", cx)
                        .on_click(cx.listener(|view, _, _, cx| view.show_models(cx))),
                ),
            )
        };
        let can_try = self.remembering(cx) && self.status != MemoryStatus::WaitingForModel;
        let retry = Self::quiet_press(
            "memory-retry-failed",
            if trying {
                "Trying again…"
            } else {
                "Try again"
            },
            cx,
        )
        .on_click(cx.listener(|view, _, _, cx| view.change(MemoryAction::RetryFailed, cx)));
        Some(parts::problem(
            "memory-capture-help",
            words,
            Some(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.medium)
                    .child(design::in_sight(design::resting(
                        retry,
                        !can_try || self.changes.loading,
                        cx,
                    )))
                    .children(press.map(design::in_sight))
                    .into_any_element(),
            ),
            cx,
        ))
    }

    fn activity_line(
        &self,
        index: usize,
        item: &sovra_core::MemoryActivity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let source = item.episode_id.clone();
        let when = self.when(item.created_at);
        let (icon, state) = match item.state {
            sovra_core::MemoryJobState::Failed => (IconName::CircleAlert, State::Failed),
            sovra_core::MemoryJobState::Cancelled => (IconName::Ban, State::Fine),
            sovra_core::MemoryJobState::Complete => (IconName::CircleCheck, State::Fine),
            sovra_core::MemoryJobState::Pending | sovra_core::MemoryJobState::Processing => {
                (IconName::Clock, State::Fine)
            }
        };
        let words = activity_words(item);
        parts::row(cx)
            .child(design::in_sight(
                parts::line(
                    ("memory-activity-source", index),
                    format!("{words}. {when}. Read the message"),
                    Line {
                        icon,
                        state,
                        name: words.into(),
                        detail: when.into(),
                        told: None,
                    },
                    false,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.page_focus.focus(window, cx);
                    view.read_record(source.clone(), cx);
                })),
            ))
            .into_any_element()
    }
}

/// What came of reading one message.
fn activity_words(item: &sovra_core::MemoryActivity) -> String {
    use sovra_core::MemoryJobState;
    match item.state {
        MemoryJobState::Pending => "Waiting to be read".into(),
        MemoryJobState::Processing => "Being read now".into(),
        MemoryJobState::Complete => match item.saved {
            0 => "Read, nothing new in it".into(),
            count => format!("{} saved", details(count)),
        },
        MemoryJobState::Failed => item
            .error
            .as_deref()
            .map_or_else(|| "Could not be read".into(), plain_reason),
        MemoryJobState::Cancelled => "Not read, because remembering was switched off".into(),
    }
}
