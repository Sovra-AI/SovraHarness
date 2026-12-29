//! Delegated tasks started by Sovra share their main session's conversation
//! and permissions. Their reports are readable here, with no invented inbox.
use super::*;
use std::fmt::Write as _;

impl CodeView {
    pub(in crate::code_view) fn delegated_tasks(
        &self,
        session: &str,
        transcript: &CodeTranscript,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let count = transcript.subagents().count();
        if count == 0 {
            return None;
        }
        let t = design::tokens(cx);
        let running = transcript
            .subagents()
            .filter(|call| !call.state.settled())
            .count();
        let mut title = providers::count(count, "subagent");
        if running != 0 {
            let _ = write!(title, " · {running} active");
        }
        let key = format!("delegated:{session}");
        let open = self.expanded.contains(&key);
        let mut list = v_flex().w_full().min_w_0().gap(t.space.small).child(
            design::button("code-session-subagents", title, cx)
                .icon(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .small()
                .selected(open)
                .toggled(open)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !view.expanded.remove(&key) {
                        view.expanded.insert(key.clone());
                    }
                    cx.notify();
                })),
        );
        if open {
            list = list.sovra_surface(Surface::Matte, cx).rounded(t.radius.card).p(t.space.small)
                .child(caption("These subagents report back here. Send messages and answer requests in the main conversation.",cx));
            for call in transcript.subagents().rev() {
                let id = format!("{session}-{}", call.call_id);
                let key = format!("delegated:{session}:{}", call.call_id);
                let selected = self.expanded.contains(&key);
                let title = format!("{} · {}", visible(&call.summary), call.state.label());
                let report = if call.output.is_empty() {
                    call.note.as_deref()
                } else {
                    Some(call.output.as_str())
                };
                let Some(report) = report.filter(|s| !s.trim().is_empty()) else {
                    list = list.child(caption(title, cx));
                    continue;
                };
                // One control tall. A wrapped card is taller than the conversation
                // left above the message box, and its middle then sits on Files.
                list = list.child(
                    design::button(format!("code-session-subagent-{id}"), "", cx)
                        .ghost()
                        .w_full()
                        .min_w_0()
                        .max_w_full()
                        .h(t.layout.control_height)
                        .max_h(t.layout.control_height)
                        .overflow_hidden()
                        .selected(selected)
                        .toggled(selected)
                        .accessibility_label(title.clone())
                        .icon(if selected {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .truncate()
                                .child(title),
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !view.expanded.remove(&key) {
                                view.expanded.insert(key.clone());
                            }
                            cx.notify();
                        })),
                );
                if selected {
                    let report = visible(report).into_owned();
                    list = list.child(
                        div()
                            .id(gpui_kit::SharedString::from(format!(
                                "code-session-subagent-report-{id}"
                            )))
                            .test_support()
                            .role(Role::Note)
                            .aria_label(report.clone())
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .p(t.space.small)
                            .child(report),
                    );
                }
            }
        }
        Some(list.into_any_element())
    }
}
