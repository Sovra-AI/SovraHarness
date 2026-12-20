//! The Terminal strip: the project's own shell, as `OpenCode`'s terminal pane.
//! Keys typed while it has focus go to the shell; the runtime sends back what the
//! screen shows.

use super::*;
use gpui_kit::KeyDownEvent;
use sovra_core::code::console::{
    ConsoleScreen, PANE_ROWS, PaneWidth, key_bytes, pane_cols, paste_bytes,
};

impl CodeView {
    fn console_width(&self) -> u16 {
        pane_cols(match self.width_class {
            design::WidthClass::Compact => PaneWidth::Narrow,
            design::WidthClass::Medium => PaneWidth::Middle,
            design::WidthClass::Expanded
            | design::WidthClass::Large
            | design::WidthClass::ExtraLarge => PaneWidth::Wide,
        })
    }

    /// Opens the Terminal strip, starting the shell if it isn't running.
    pub(super) fn open_console(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.notice = Some("The terminal is used from the computer itself.".into());
            cx.notify();
            return;
        }
        self.console_cols = self.console_width();
        self.dispatch(
            CodeCommand::ConsoleOpen {
                session_id: session_id.to_owned(),
                cols: self.console_cols,
                rows: PANE_ROWS,
            },
            cx,
        );
        self.panels.strip = Strip::Console;
        window.focus(&self.console_focus, cx);
        cx.notify();
    }

    fn console_key(&mut self, session_id: &str, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let data = if keys.modifiers.platform {
            // ⌘V pastes; other ⌘ shortcuts stay Sovra's.
            if keys.key != "v" {
                return;
            }
            match cx.read_from_clipboard().and_then(|item| item.text()) {
                Some(text) => paste_bytes(&text),
                None => return,
            }
        } else {
            let Some(data) = key_bytes(
                &keys.key,
                keys.key_char.as_deref(),
                keys.modifiers.control,
                keys.modifiers.alt,
            ) else {
                return;
            };
            data
        };
        cx.stop_propagation();
        self.dispatch(
            CodeCommand::ConsoleInput {
                session_id: session_id.to_owned(),
                data,
            },
            cx,
        );
    }

    pub(super) fn console_strip(
        &mut self,
        session: &CodeSessionSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let screen: Option<ConsoleScreen> = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.consoles.get(&session.id).cloned());
        // A pane that changed width gets a terminal as wide as it.
        let wanted = self.console_width();
        if screen.as_ref().is_some_and(|screen| screen.ended.is_none())
            && wanted != self.console_cols
        {
            self.console_cols = wanted;
            self.dispatch(
                CodeCommand::ConsoleResize {
                    session_id: session.id.clone(),
                    cols: wanted,
                    rows: PANE_ROWS,
                },
                cx,
            );
        }
        let id = session.id.clone();
        let ended = screen.as_ref().and_then(|screen| screen.ended.clone());
        let header = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Terminal"),
            )
            .children(ended.is_some().then(|| {
                let id = id.clone();
                design::button("code-console-again", "Start again", cx).on_click(cx.listener(
                    move |view, _, window, cx| {
                        view.dispatch(
                            CodeCommand::ConsoleClose {
                                session_id: id.clone(),
                            },
                            cx,
                        );
                        view.open_console(&id, window, cx);
                    },
                ))
            }))
            .child({
                let id = id.clone();
                design::button("code-console-end", "End terminal", cx)
                    .ghost()
                    .accessibility_label("End the terminal and its shell")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::ConsoleClose {
                                session_id: id.clone(),
                            },
                            cx,
                        );
                        view.panels.strip = Strip::None;
                        cx.notify();
                    }))
            })
            .child(
                design::button("code-console-hide", "", cx)
                    .ghost()
                    .icon(IconName::Close)
                    .accessibility_label("Hide the terminal; it keeps running")
                    .tooltip("Back to the conversation. The terminal keeps running.")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.panels.strip = Strip::None;
                        cx.notify();
                    })),
            );
        let mono = cx.theme().mono_font_family.clone();
        let mono_size = cx.theme().mono_font_size;
        let mut lines = v_flex().w_full().min_w_0();
        if let Some(screen) = &screen {
            for (index, row) in screen.rows.iter().enumerate() {
                let line = match screen.cursor {
                    Some((cursor_row, cursor_col)) if usize::from(cursor_row) == index => {
                        let chars: Vec<char> = row.chars().collect();
                        let at = usize::from(cursor_col);
                        let before: String = chars.iter().take(at).collect();
                        let under = chars.get(at).copied().unwrap_or(' ');
                        let after: String = chars.iter().skip(at + 1).collect();
                        let padding = " ".repeat(at.saturating_sub(chars.len()));
                        h_flex()
                            .child(div().child(format!("{before}{padding}")))
                            .child(
                                div()
                                    .bg(cx.theme().foreground)
                                    .text_color(t.code_background)
                                    .child(under.to_string()),
                            )
                            .child(div().child(after))
                            .into_any_element()
                    }
                    _ => div()
                        .child(if row.is_empty() {
                            " ".to_owned()
                        } else {
                            row.clone()
                        })
                        .into_any_element(),
                };
                lines = lines.child(div().whitespace_nowrap().child(line));
            }
        } else {
            lines = lines.child(div().child("Starting the terminal…"));
        }
        let key_id = id;
        // The prompt and the newest output are the last rows: keep them in view.
        let terminal = self
            .logs
            .of("console")
            .attach(
                div()
                    .id("code-console")
                    .test_support()
                    .role(Role::Terminal)
                    .aria_label(
                        screen
                            .as_ref()
                            .map(|screen| screen.rows.join("\n").trim_end().to_owned())
                            .unwrap_or_default(),
                    ),
                cx,
            )
            .track_focus(&self.console_focus)
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                view.console_key(&key_id, event, cx);
            }))
            .on_click(cx.listener(|view, _, window, cx| window.focus(&view.console_focus, cx)))
            .w_full()
            .min_w_0()
            .max_h(t.diff.max_height)
            .overflow_scroll()
            .rounded(t.radius.small)
            .bg(t.code_background)
            .p(t.space.compact)
            .font_family(mono)
            .text_size(mono_size)
            .child(lines);
        v_flex()
            .id("code-console-panel")
            .test_support()
            .role(Role::Group)
            .aria_label("Terminal")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(header)
            .child(terminal)
            .children(ended.map(|ended| {
                div()
                    .id("code-console-ended")
                    .role(Role::Status)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(ended)
            }))
            .into_any_element()
    }
}
