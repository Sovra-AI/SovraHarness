//! The Terminal strip: the project's own shell, as `OpenCode`'s terminal pane.
//! Keys typed while it has focus go to the shell; the runtime sends back what the
//! screen shows.

use super::*;
use gpui_kit::{FontWeight, KeyDownEvent, ScrollEvent};
use sovra_core::code::console::{
    ConsoleScreen, ConsoleSpan, PANE_ROWS, PaneWidth, key_bytes, pane_cols, paste_bytes, row_spans,
};

/// Part of a line the wheel has moved but the terminal has not yet scrolled: a
/// touchpad sends many moves smaller than a line.
#[derive(Default)]
struct WheelRemainder(f32);

impl gpui_kit::Global for WheelRemainder {}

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

    fn console_scroll(&mut self, session_id: &str, lines: i32, cx: &mut Context<Self>) {
        if lines != 0 {
            self.dispatch(
                CodeCommand::ConsoleScroll {
                    session_id: session_id.to_owned(),
                    lines,
                },
                cx,
            );
        }
    }

    /// One stretch of a terminal row in the colours its program asked for.
    fn console_span(span: ConsoleSpan, cx: &App) -> gpui_kit::Div {
        let t = design::tokens(cx);
        let style = span.style;
        let ink = t.terminal_colour(style.fg).unwrap_or(if style.dim {
            t.text_secondary
        } else {
            cx.theme().foreground
        });
        let paper = t.terminal_colour(style.bg);
        // The cursor is the reverse of what it sits on, as is inverse text.
        let (ink, paper) = if style.inverse == span.cursor {
            (ink, paper)
        } else {
            (paper.unwrap_or(t.code_background), Some(ink))
        };
        // Text on a painted background has to stand out from it. The named colours
        // are this theme's inks, so "white on red" or plain text on a program's own
        // dark bar can come out dark on dark: take whichever of the pane's two
        // colours shows instead.
        let ink = match paper {
            Some(paper) if (ink.l - paper.l).abs() < t.terminal_min_lightness_gap => {
                let (text, page) = (cx.theme().foreground, t.code_background);
                let (light, dark) = if text.l > page.l {
                    (text, page)
                } else {
                    (page, text)
                };
                if paper.l < 0.5 { light } else { dark }
            }
            _ => ink,
        };
        let mut part = div().flex_shrink_0().text_color(ink).child(span.text);
        if let Some(paper) = paper {
            part = part.bg(paper);
        }
        if style.bold {
            part = part.font_weight(FontWeight::BOLD);
        }
        if style.italic {
            part = part.italic();
        }
        if style.underline {
            part = part.underline();
        }
        part
    }

    fn console_key(&mut self, session_id: &str, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        // Shift+Page Up and Down look through earlier output, as in other terminals.
        if keys.modifiers.shift && matches!(keys.key.as_str(), "pageup" | "pagedown") {
            let page = i32::from(PANE_ROWS) - 1;
            cx.stop_propagation();
            self.console_scroll(
                session_id,
                if keys.key == "pageup" { page } else { -page },
                cx,
            );
            return;
        }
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
                let cursor = screen
                    .cursor
                    .filter(|(cursor_row, _)| usize::from(*cursor_row) == index)
                    .map(|(_, column)| column);
                let runs = screen.styles.get(index).map_or(&[][..], Vec::as_slice);
                let spans = row_spans(row, runs, cursor);
                let line = if spans.is_empty() {
                    // An empty row still takes a line.
                    h_flex().child(" ")
                } else {
                    h_flex().children(spans.into_iter().map(|span| Self::console_span(span, cx)))
                };
                lines = lines.child(line.whitespace_nowrap());
            }
        } else {
            lines = lines.child(div().child("Starting the terminal…"));
        }
        let scrolled = screen.as_ref().map_or(0, |screen| screen.scrolled);
        // Whether the whole terminal is in view. In a short window it is taller than
        // the space it has, and the wheel must stay with the page there, or the rows
        // out of view could never be reached.
        let in_view = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = in_view.clone();
        let slack = t.layout.hairline;
        let watch = gpui_kit::canvas(
            move |bounds: gpui_kit::Bounds<gpui_kit::Pixels>, window, _| {
                let shown = window.content_mask().bounds;
                seen.set(
                    bounds.top() >= shown.top() - slack
                        && bounds.bottom() <= shown.bottom() + slack,
                );
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let history = screen.as_ref().map_or(0, |screen| screen.history);
        let wheel_id = id.clone();
        let newest_id = id.clone();
        let key_id = id;
        let terminal = div()
            .id("code-console")
            .test_support()
            .role(Role::Terminal)
            .aria_label(
                screen
                    .as_ref()
                    .map(|screen| screen.rows.join("\n").trim_end().to_owned())
                    .unwrap_or_default(),
            )
            .track_focus(&self.console_focus)
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                view.console_key(&key_id, event, cx);
            }))
            .on_click(cx.listener(|view, _, window, cx| window.focus(&view.console_focus, cx)))
            .on_scroll(cx.listener(move |view, event: &ScrollEvent, window, cx| {
                // The wheel looks through earlier output. With none that way, it is
                // left to the page, which may need scrolling to reach the last row.
                let line = window.line_height();
                let moved = event.delta.pixel_delta(line).y / line;
                let room = if moved > 0. {
                    scrolled < history
                } else {
                    scrolled > 0
                };
                if !room || !in_view.get() {
                    return;
                }
                let total = cx.default_global::<WheelRemainder>().0 + moved;
                let whole = total.trunc();
                cx.default_global::<WheelRemainder>().0 = total - whole;
                cx.stop_propagation();
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "a wheel move is a few lines; the value is clamped first"
                )]
                let lines = whole.clamp(-1_000., 1_000.) as i32;
                view.console_scroll(&wheel_id, lines, cx);
            }))
            .w_full()
            .min_w_0()
            .relative()
            .overflow_x_scroll()
            .rounded(t.radius.small)
            .bg(t.code_background)
            .p(t.space.compact)
            .font_family(mono)
            .text_size(mono_size)
            .child(lines)
            .child(watch);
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
            .children((scrolled > 0).then(|| {
                h_flex()
                    .id("code-console-earlier")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Showing earlier output. Typing returns to the newest.")
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child("Showing earlier output. Typing returns to the newest."),
                    )
                    .child(
                        design::button("code-console-newest", "Back to newest", cx)
                            .ghost()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.console_scroll(&newest_id, -i32::MAX, cx);
                            })),
                    )
            }))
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
