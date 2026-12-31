//! The project terminal, shared by the full page, split view and live panes.
//! Keys typed while it has focus go to the shell; the runtime sends back what the
//! screen shows.

mod page;
mod session;

use super::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    FontWeight, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, ScrollEvent,
};
pub(super) use page::TerminalPage;
use sovra_core::code::console::{
    AGENT, ConsoleScreen, ConsoleSelection, ConsoleSpan, FIRST, MAX_PER_AGENT, PANE_ROWS,
    PaneWidth, cell_at, fit, key_bytes, next_number, pane_cols, paste_bytes, row_spans_selected,
    shifted_key_bytes,
};

/// The key context of a terminal that has the keyboard. Keys bound here win over
/// the workspace's own, so the program in the terminal gets them.
pub(super) const TERMINAL_KEYS: &str = "CodeTerminal";

/// What the Terminal strip keeps between frames. It is here, not in the page's own
/// state, because nothing else on the page uses it.
#[derive(Default)]
struct ConsolePanes {
    /// Part of a line the wheel has moved but the terminal has not yet scrolled: a
    /// touchpad sends many moves smaller than a line.
    wheel: f32,
    /// Which of each agent's terminals is showing.
    shown: HashMap<String, u32>,
    /// Columns that fit each terminal box, as last measured on screen, by
    /// [`Place::key`].
    fits: HashMap<String, (u16, u16)>,
    /// Where keys go for each terminal that is a pane of its own.
    focus: HashMap<(String, u32), gpui_kit::FocusHandle>,
    /// The terminal pane to give the keyboard to once it is drawn.
    focus_next: Option<(String, u32)>,
    /// Columns and rows each open terminal was last given.
    given: HashMap<(String, u32), (u16, u16)>,
    /// Where each terminal's first character was last drawn and how big one is
    /// there, by [`Place::key`]: what turns the pointer's place into a cell.
    metrics: HashMap<String, Metrics>,
    /// The drag that is selecting text: the terminal and the cell pressed on.
    drag: Option<(String, u32, (u16, u16))>,
    selection: Option<Selected>,
    /// The person asked for the terminal (`/code-terminal`) and it has not been
    /// opened yet: Code may still be loading which agent was open.
    wanted: bool,
}

impl gpui_kit::Global for ConsolePanes {}

#[derive(Clone, Copy, PartialEq)]
struct Metrics {
    origin: Point<Pixels>,
    cell: Pixels,
    line: Pixels,
    /// The room between the box's edge and its first character.
    inset: Pixels,
}

/// The text the person selected in one terminal.
struct Selected {
    session: String,
    console: u32,
    cells: ConsoleSelection,
    /// The words, as they were when selected.
    text: String,
    /// The screen they were selected on. Once the terminal shows something else
    /// the same cells hold other words, so the selection ends.
    rows: Vec<String>,
    copied: bool,
}

/// Each presentation measures its own space. All three talk to the same shell.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Strip,
    Pane,
    Page,
}

impl Place {
    /// What the measured width of a terminal's box is kept under. The strip shows
    /// one terminal at a time in the same box; each pane has its own.
    fn key(self, session_id: &str, console: u32) -> String {
        match self {
            Self::Strip => session_id.to_owned(),
            Self::Page => format!("page\0{session_id}"),
            Self::Pane => format!("{session_id}\u{0}{console}"),
        }
    }

    /// The strip's controls keep their names; a pane's carry its mark, since
    /// several panes are on the page at once.
    fn id(self, strip: &'static str, pane: &'static str, mark: usize) -> gpui_kit::ElementId {
        match self {
            Self::Strip | Self::Page => strip.into(),
            Self::Pane => (pane, mark).into(),
        }
    }
}

/// The number in a terminal pane's control names: its agent's number, then its own.
pub(super) fn pane_mark(agent: Option<u32>, console: u32) -> usize {
    usize::try_from(agent.unwrap_or(0) * 10 + console).unwrap_or(0)
}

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

    /// The numbers of this agent's open terminals, lowest first.
    fn consoles_open(&self, session_id: &str, cx: &App) -> Vec<u32> {
        self.shell
            .upgrade()
            .and_then(|shell| {
                let open = shell.read(cx).state.code.consoles.get(session_id)?;
                // A session's own program is its page, not one of its terminals.
                Some(
                    open.keys()
                        .copied()
                        .filter(|&number| number != AGENT)
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    /// The terminal that shows for this agent: the one last chosen while it is
    /// still open, else the lowest open one, else the first.
    fn console_shown(&self, session_id: &str, cx: &App) -> u32 {
        let open = self.consoles_open(session_id, cx);
        let chosen = cx
            .try_global::<ConsolePanes>()
            .and_then(|panes| panes.shown.get(session_id).copied());
        match chosen {
            Some(chosen) if open.is_empty() || open.contains(&chosen) => chosen,
            _ => open.first().copied().unwrap_or(FIRST),
        }
    }

    /// Skills and slash commands ask for the page only. No text is sent to a shell.
    pub(crate) fn show_terminal(cx: &mut Context<Self>) {
        if !crate::remote_control_view::decline_phone_action("Open Terminal on the computer.", cx) {
            cx.default_global::<ConsolePanes>().wanted = true;
            cx.notify();
        }
    }

    pub(super) fn open_wanted_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx
            .try_global::<ConsolePanes>()
            .is_some_and(|panes| panes.wanted)
        {
            return;
        }
        // A shortcut can arrive while the projects are loading.
        if self.pending.is_some()
            && self
                .shell
                .upgrade()
                .is_some_and(|shell| !shell.read(cx).state.code.loaded)
        {
            return;
        }
        cx.default_global::<ConsolePanes>().wanted = false;
        // Asked for, so it opens; it is never closed by asking again.
        if self.terminal_docked(cx) {
            window.focus(&self.console_focus, cx);
        } else {
            self.toggle_terminal(window, cx);
        }
    }

    /// Whether this session's terminal stands under its conversation now.
    pub(super) fn terminal_docked(&self, cx: &App) -> bool {
        self.page == Page::Session
            && self
                .active(cx)
                .is_some_and(|session| self.docked_terminals.contains(&session.id))
    }

    /// The **Terminal** button and `/code-terminal`: in a session its terminal opens
    /// at the bottom, under the conversation, and closes again; anywhere else the
    /// project's terminal has the page.
    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_terminal_page(cx) {
            return;
        }
        let session = self.active(cx).filter(|_| self.page == Page::Session);
        match session {
            None => self.show_terminal_page(window, cx),
            Some(_) if self.terminal_docked(cx) => self.hide_terminal(cx),
            Some(session) => self.open_console(&session.id, window, cx),
        }
    }

    /// The terminal leaves the page; its shell keeps running.
    pub(super) fn hide_terminal(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.active(cx) {
            self.docked_terminals.remove(&session.id);
        }
        cx.notify();
    }

    /// Opens the terminal under the session on the one that was showing, starting
    /// its shell if it isn't running.
    pub(super) fn open_console(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let console = self.console_shown(session_id, cx);
        self.open_console_number(session_id, console, window, cx);
    }

    /// Shows this one of the agent's terminals, starting its shell if it isn't running.
    pub(super) fn open_console_number(
        &mut self,
        session_id: &str,
        console: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.notice = Some("The terminal is used from the computer itself.".into());
            cx.notify();
            return;
        }
        self.launch_console(session_id, console, Place::Strip, cx);
        self.docked_terminals.insert(session_id.to_owned());
        window.focus(&self.console_focus, cx);
        cx.notify();
    }

    fn launch_console(
        &mut self,
        session_id: &str,
        console: u32,
        place: Place,
        cx: &mut Context<Self>,
    ) {
        self.console_cols = self.console_width();
        let fallback = self.console_cols;
        let panes = cx.default_global::<ConsolePanes>();
        let (cols, rows) = panes
            .fits
            .get(&place.key(session_id, console))
            .copied()
            .unwrap_or((fallback, PANE_ROWS));
        panes.shown.insert(session_id.to_owned(), console);
        panes
            .given
            .insert((session_id.to_owned(), console), (cols, rows));
        self.dispatch(
            CodeCommand::ConsoleOpen {
                session_id: session_id.to_owned(),
                console,
                cols,
                rows,
            },
            cx,
        );
    }

    /// Ends one of the agent's terminals and forgets what was kept for it.
    fn close_console(&mut self, session_id: &str, console: u32, cx: &mut Context<Self>) {
        if crate::remote_control_view::decline_phone_action("End the terminal on the computer.", cx)
        {
            return;
        }
        let panes = cx.default_global::<ConsolePanes>();
        let key = (session_id.to_owned(), console);
        panes.given.remove(&key);
        panes.focus.remove(&key);
        panes.focus_next.take_if(|pending| *pending == key);
        panes
            .selection
            .take_if(|picked| picked.session == session_id && picked.console == console);
        panes
            .drag
            .take_if(|(session, number, _)| session == session_id && *number == console);
        panes.metrics.remove(&Place::Pane.key(session_id, console));
        panes.fits.remove(&Place::Pane.key(session_id, console));
        self.dispatch(
            CodeCommand::ConsoleClose {
                session_id: session_id.to_owned(),
                console,
            },
            cx,
        );
    }

    fn console_scroll(
        &mut self,
        session_id: &str,
        console: u32,
        lines: i32,
        cx: &mut Context<Self>,
    ) {
        if lines != 0 {
            self.dispatch(
                CodeCommand::ConsoleScroll {
                    session_id: session_id.to_owned(),
                    console,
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
        // Selected text is reversed too, so it stands out in any colours.
        let reversed = (style.inverse != span.cursor) != span.selected;
        let (ink, paper) = if reversed {
            (paper.unwrap_or(t.code_background), Some(ink))
        } else {
            (ink, paper)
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

    fn console_key(
        &mut self,
        session_id: &str,
        shown: u32,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.console_keystroke(session_id, shown, &event.keystroke, cx);
    }

    /// A key Sovra would otherwise keep for itself (Esc, Tab, Shift+Tab,
    /// Shift+Enter), given to the program instead.
    fn console_named_key(
        &mut self,
        session_id: &str,
        shown: u32,
        key: &'static str,
        cx: &mut Context<Self>,
    ) {
        if let Ok(keys) = Keystroke::parse(key) {
            self.console_keystroke(session_id, shown, &keys, cx);
        }
    }

    fn console_keystroke(
        &mut self,
        session_id: &str,
        shown: u32,
        keys: &Keystroke,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::decline_phone_action("Use the terminal on the computer.", cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.page == Page::Terminal
            && self.terminal_page.guard_input(session_id, shown, &keys.key)
        {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Shift+Page Up and Down look through earlier output, as in other terminals.
        if keys.modifiers.shift && matches!(keys.key.as_str(), "pageup" | "pagedown") {
            // A page is what this terminal shows: a tall pane shows more rows.
            let rows = cx
                .try_global::<ConsolePanes>()
                .and_then(|panes| panes.given.get(&(session_id.to_owned(), shown)))
                .map_or(PANE_ROWS, |given| given.1);
            let page = i32::from(rows) - 1;
            cx.stop_propagation();
            self.console_scroll(
                session_id,
                shown,
                if keys.key == "pageup" { page } else { -page },
                cx,
            );
            return;
        }
        let (modes, ended) = self
            .shell
            .upgrade()
            .and_then(|shell| {
                let consoles = &shell.read(cx).state.code.consoles;
                let screen = consoles.get(session_id)?.get(&shown)?;
                Some((screen.key_modes(), screen.ended.is_some()))
            })
            .unwrap_or_default();
        // Ctrl+Shift+V pastes, as in other terminals on Linux and Windows: plain
        // Ctrl+V belongs to the program in the terminal.
        let paste_chord = keys.modifiers.control && keys.modifiers.shift && keys.key == "v";
        // Ctrl+Shift+C (⌘C on a Mac) copies what is selected: plain Ctrl+C stops
        // the program in the terminal, as it always has.
        let chord = keys.modifiers.platform || (keys.modifiers.control && keys.modifiers.shift);
        if chord && keys.key == "c" {
            cx.stop_propagation();
            Self::copy_selection(session_id, shown, cx);
            return;
        }
        // An exited program still has output to scroll through and copy.
        if ended {
            return;
        }
        let data = if keys.modifiers.platform || paste_chord {
            // ⌘V pastes; other ⌘ shortcuts stay Sovra's.
            if keys.key != "v" {
                return;
            }
            match cx.read_from_clipboard().and_then(|item| item.text()) {
                Some(text) => {
                    let data = paste_bytes(&text, modes);
                    if self.page == Page::Terminal && !modes.bracketed_paste && data.contains('\r')
                    {
                        cx.stop_propagation();
                        self.terminal_page.confirm_paste(session_id, shown, data);
                        cx.notify();
                        return;
                    }
                    data
                }
                None => return,
            }
        } else if let Some(data) = keys
            .modifiers
            .shift
            .then(|| shifted_key_bytes(&keys.key))
            .flatten()
        {
            data.to_owned()
        } else {
            let Some(data) = key_bytes(
                &keys.key,
                keys.key_char.as_deref(),
                keys.modifiers.control,
                keys.modifiers.alt,
                modes,
            ) else {
                return;
            };
            data
        };
        cx.stop_propagation();
        self.send_console_input(session_id, shown, data, cx);
    }

    fn send_console_input(
        &mut self,
        session_id: &str,
        shown: u32,
        data: String,
        cx: &mut Context<Self>,
    ) {
        // What is typed changes the screen; the selection was of the old one.
        cx.default_global::<ConsolePanes>().selection = None;
        self.dispatch(
            CodeCommand::ConsoleInput {
                session_id: session_id.to_owned(),
                console: shown,
                data,
            },
            cx,
        );
    }

    /// The page and conversation strip share the same numbered terminals.
    fn choose_console(
        &mut self,
        id: &str,
        number: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == Page::Terminal {
            self.focus_shell(id, number, window, cx);
        } else {
            self.open_console_number(id, number, window, cx);
        }
    }

    fn terminal_add(id: &str, open: &[u32], cx: &Context<Self>) -> Option<AnyElement> {
        if open.is_empty() || open.len() >= MAX_PER_AGENT {
            return None;
        }
        let next = next_number(open.iter().copied());
        let id = id.to_owned();
        Some(
            design::button("code-console-add", "", cx)
                .ghost()
                .icon(IconName::Plus)
                .accessibility_label("Open another terminal")
                .tooltip("Open another terminal in the same starting folder")
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.choose_console(&id, next, window, cx);
                }))
                .into_any_element(),
        )
    }

    fn terminal_tabs(id: &str, number: u32, open: &[u32], cx: &Context<Self>) -> AnyElement {
        h_flex()
            .id("code-console-tabs")
            .test_support()
            .role(Role::Group)
            .aria_label("Terminals in this folder")
            .max_w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .gap(design::tokens(cx).space.compact)
            .children(open.iter().map(|&tab| {
                let id = id.to_owned();
                let selected = number == tab;
                let button = design::button(
                    ("code-console-tab", usize::try_from(tab).unwrap_or(0)),
                    tab.to_string(),
                    cx,
                )
                .selected(selected)
                .toggled(selected)
                .accessibility_label(if selected {
                    format!("Terminal {tab}, showing")
                } else {
                    format!("Show terminal {tab}")
                });
                let button = if selected { button } else { button.ghost() };
                button.on_click(cx.listener(move |view, _, window, cx| {
                    view.choose_console(&id, tab, window, cx);
                }))
            }))
            .into_any_element()
    }

    /// The session's terminal, at the bottom: one line of controls, and the terminal
    /// in all the height the person gave it.
    pub(super) fn session_terminal(
        &mut self,
        session: &CodeSessionSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let open = self.consoles_open(&session.id, cx);
        let console = self.console_shown(&session.id, cx);
        let screen = self.terminal_screen(&session.id, console, Place::Strip, cx);
        let compact = self.width_class == design::WidthClass::Compact;
        let id = session.id.clone();
        let ended = screen.as_ref().is_some_and(|screen| screen.ended.is_some());
        let scrolled = screen.as_ref().is_some_and(|screen| screen.scrolled > 0);
        let title = screen
            .as_ref()
            .map(|screen| screen.title.clone())
            .unwrap_or_default();
        let others = open.iter().any(|&number| number != console);
        let header = h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.compact)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .truncate()
                    .child(match (open.len() > 1, title.is_empty()) {
                        (false, true) => "Terminal".to_owned(),
                        (false, false) => format!("Terminal · {title}"),
                        (true, true) => format!("Terminal {console}"),
                        (true, false) => format!("Terminal {console} · {title}"),
                    }),
            )
            // In this line, not under the terminal: a line more there would give the
            // shell a new size every time somebody looks back.
            .children(scrolled.then(|| {
                div()
                    .id("code-console-earlier")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Showing earlier output. Typing returns to the newest.")
                    .flex_shrink_0()
                    .child(Self::back_to_newest(
                        &id,
                        console,
                        "code-console-newest",
                        compact,
                        cx,
                    ))
            }))
            .children((open.len() > 1).then(|| Self::terminal_tabs(&id, console, &open, cx)))
            .children(Self::terminal_add(&id, &open, cx))
            .children(ended.then(|| {
                let id = id.clone();
                design::bar_button(
                    "code-console-again",
                    "Start again",
                    IconName::RefreshCw,
                    compact,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.close_console(&id, console, cx);
                    view.open_console_number(&id, console, window, cx);
                }))
            }))
            .child(
                design::button("code-console-full", "", cx)
                    .ghost()
                    .icon(IconName::Maximize)
                    .accessibility_label("Give the terminal the whole page")
                    .tooltip("Give the terminal the whole page. Terminal brings you back.")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.show_terminal_page(window, cx);
                    })),
            )
            .child(
                design::button("code-console-end", "", cx)
                    .ghost()
                    .icon(IconName::Trash)
                    .accessibility_label("End the terminal and its shell")
                    .tooltip("End this terminal and what runs in it")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.close_console(&id, console, cx);
                        // The session's other terminals stay; the next one shows.
                        if !others {
                            view.hide_terminal(cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                design::button("code-console-hide", "", cx)
                    .ghost()
                    .icon(IconName::Close)
                    .accessibility_label("Hide the terminal; it keeps running")
                    .tooltip("Hide the terminal. It keeps running.")
                    .on_click(cx.listener(|view, _, _, cx| view.hide_terminal(cx))),
            );
        let terminal =
            self.terminal_box(&session.id, console, screen.as_ref(), Place::Strip, 0, cx);
        v_flex()
            .id("code-console-panel")
            .test_support()
            .role(Role::Group)
            .aria_label("Terminal")
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(header)
            .child(
                // Only a very short panel is less high than a terminal can be.
                v_flex()
                    .id("code-console-scroll")
                    .test_support()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .gap(t.space.compact)
                    .overflow_y_scroll()
                    .child(terminal)
                    .children(Self::terminal_notes(
                        &session.id,
                        console,
                        screen.as_ref(),
                        Place::Strip,
                        0,
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// The screen of one terminal, after telling its shell the width its box was
    /// last seen to have: as many characters as were measured to fit, or the
    /// pane's width class until the box has been drawn once.
    fn terminal_screen(
        &mut self,
        session_id: &str,
        console: u32,
        place: Place,
        cx: &mut Context<Self>,
    ) -> Option<ConsoleScreen> {
        let screen: Option<ConsoleScreen> = self.shell.upgrade().and_then(|shell| {
            let consoles = &shell.read(cx).state.code.consoles;
            consoles.get(session_id)?.get(&console).cloned()
        });
        self.console_cols = self.console_width();
        let fallback = self.console_cols;
        let panes = cx.default_global::<ConsolePanes>();
        let wanted = panes
            .fits
            .get(&place.key(session_id, console))
            .copied()
            .unwrap_or((fallback, PANE_ROWS));
        let key = (session_id.to_owned(), console);
        self.terminals_drawn.insert(key.clone());
        if screen.as_ref().is_some_and(|screen| screen.ended.is_none())
            && panes.given.get(&key) != Some(&wanted)
        {
            panes.given.insert(key, wanted);
            self.dispatch(
                CodeCommand::ConsoleResize {
                    session_id: session_id.to_owned(),
                    console,
                    cols: wanted.0,
                    rows: wanted.1,
                },
                cx,
            );
        }
        screen
    }

    /// Where keys go for this terminal. The strip has one place for whichever
    /// terminal it shows; every pane has its own, so each can be typed in.
    fn terminal_focus(
        &self,
        session_id: &str,
        console: u32,
        place: Place,
        cx: &mut Context<Self>,
    ) -> gpui_kit::FocusHandle {
        if place == Place::Strip {
            return self.console_focus.clone();
        }
        let key = (session_id.to_owned(), console);
        if let Some(handle) = cx
            .try_global::<ConsolePanes>()
            .and_then(|panes| panes.focus.get(&key))
        {
            return handle.clone();
        }
        let handle = cx.focus_handle();
        cx.default_global::<ConsolePanes>()
            .focus
            .insert(key, handle.clone());
        handle
    }

    /// The terminal itself: its rows in the program's colours, taking keys, the
    /// wheel and a click, and measuring how many characters fit across it.
    fn terminal_box(
        &mut self,
        session_id: &str,
        console: u32,
        screen: Option<&ConsoleScreen>,
        place: Place,
        mark: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mono = cx.theme().mono_font_family.clone();
        let mono_size = cx.theme().mono_font_size;
        let mut lines = v_flex().w_full().min_w_0();
        let panes = cx.default_global::<ConsolePanes>();
        if panes.selection.as_ref().is_some_and(|picked| {
            picked.session == session_id
                && picked.console == console
                && screen.is_none_or(|screen| screen.rows != picked.rows)
        }) {
            panes.selection = None;
        }
        let selection = panes
            .selection
            .as_ref()
            .filter(|picked| picked.session == session_id && picked.console == console)
            .map(|picked| picked.cells);
        // Each row is given the line height the box was measured with, so the rows
        // counted to fit, the rows drawn and the row under the pointer all agree
        // whatever a font rounds its own height to.
        let pitch = panes
            .metrics
            .get(&place.key(session_id, console))
            .map(|metrics| metrics.line);
        if let Some(screen) = screen {
            for (index, row) in screen.rows.iter().enumerate() {
                let picked = selection
                    .and_then(|cells| cells.columns(u16::try_from(index).unwrap_or(u16::MAX)));
                let cursor = screen
                    .cursor
                    .filter(|(cursor_row, _)| usize::from(*cursor_row) == index)
                    .map(|(_, column)| column);
                let runs = screen.styles.get(index).map_or(&[][..], Vec::as_slice);
                let spans = row_spans_selected(row, runs, cursor, picked);
                let line = if spans.is_empty() {
                    // An empty row still takes a line.
                    h_flex().child(" ")
                } else {
                    h_flex().children(spans.into_iter().map(|span| Self::console_span(span, cx)))
                };
                lines = lines.child(
                    line.whitespace_nowrap()
                        .when_some(pitch, gpui_kit::Styled::h),
                );
            }
        } else {
            lines = lines.child(div().child("Starting the terminal…"));
        }
        let scrolled = screen.map_or(0, |screen| screen.scrolled);
        // Whether the whole terminal is in view. In a short window it is taller than
        // the space it has, and the wheel must stay with the page there, or the rows
        // out of view could never be reached.
        let in_view = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = in_view.clone();
        let slack = t.layout.hairline;
        let padding = t.space.compact;
        let measured_for = place.key(session_id, console);
        let page = cx.weak_entity();
        let watch = gpui_kit::canvas(
            move |bounds: gpui_kit::Bounds<Pixels>, window, cx| {
                let shown = window.content_mask().bounds;
                seen.set(
                    bounds.top() >= shown.top() - slack
                        && bounds.bottom() <= shown.bottom() + slack,
                );
                // How many characters fit across the box, in the font it is drawn
                // in. This runs on every draw, so a new window measures afresh.
                let style = window.text_style();
                let rem = window.rem_size();
                let size = style.font_size.to_pixels(rem);
                let font = window.text_system().resolve_font(&style.font());
                let Ok(cell) = window.text_system().em_advance(font, size) else {
                    return;
                };
                if cell <= gpui_kit::px(0.) {
                    return;
                }
                let inset = padding.to_pixels(rem);
                let room = bounds.size.width - inset * 2.;
                // The rows that fit down the box, which is as tall as its place. A
                // hair more than measured: pixel snapping can leave a box made for
                // twenty rows a fraction short of twenty.
                let down = (bounds.size.height - inset * 2. + slack) / window.line_height();
                let fitted = fit(room / cell, down);
                let panes = cx.default_global::<ConsolePanes>();
                panes.metrics.insert(
                    measured_for.clone(),
                    Metrics {
                        origin: bounds.origin + gpui_kit::point(inset, inset),
                        cell,
                        line: window.line_height(),
                        inset,
                    },
                );
                if panes.fits.get(&measured_for) != Some(&fitted) {
                    panes.fits.insert(measured_for.clone(), fitted);
                    // Drawn again so the terminal is told its new size.
                    window.on_next_frame(move |_, cx| {
                        page.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        // Copy sits by the selection itself, over the terminal, so nothing moves
        // under the pointer and it is in view wherever the terminal is scrolled to.
        let picked = cx.try_global::<ConsolePanes>().and_then(|panes| {
            let picked = panes.selection.as_ref()?;
            let metrics = panes.metrics.get(&place.key(session_id, console))?;
            (picked.session == session_id && picked.console == console).then_some((
                picked.cells,
                picked.copied,
                metrics.line,
                metrics.inset,
            ))
        });
        let chip = picked.map(|(cells, copied, line, inset)| {
            let words = if copied {
                "Copied. Paste it anywhere."
            } else if cfg!(target_os = "macos") {
                "Text selected. Copy it with the button or ⌘C."
            } else {
                "Text selected. Copy it with the button or Ctrl+Shift+C."
            };
            let first = f32::from(cells.from.0.min(cells.to.0));
            let last = f32::from(cells.from.0.max(cells.to.0));
            let rows = screen.map_or(0, |screen| screen.rows.len());
            let copy_id = session_id.to_owned();
            let chip = h_flex()
                .id(place.id("code-console-selected", "pane-console-selected", mark))
                .test_support()
                .role(Role::Status)
                .aria_label(words)
                .absolute()
                .right(padding)
                // A press here is for the button, not the start of a new selection.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    design::floating_button(
                        place.id("code-console-copy", "pane-console-copy", mark),
                        if copied { "Copied" } else { "Copy" },
                        cx,
                    )
                    .small()
                    .icon(if copied {
                        IconName::Check
                    } else {
                        IconName::Copy
                    })
                    .accessibility_label("Copy the selected text")
                    .tooltip(words)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        Self::copy_selection(&copy_id, console, cx);
                    })),
                );
            // Under the last selected row; above the first when that is the last
            // row of the screen.
            #[expect(
                clippy::cast_precision_loss,
                reason = "a terminal has at most a few hundred rows"
            )]
            if last + 1. < rows as f32 {
                chip.top(inset + line * (last + 1.))
            } else {
                chip.bottom(inset + line * (rows as f32 - first))
            }
        });
        let history = screen.map_or(0, |screen| screen.history);
        let wheel_id = session_id.to_owned();
        let key_id = session_id.to_owned();
        let focus = self.terminal_focus(session_id, console, place, cx);
        let click_focus = focus.clone();
        let down_focus = focus.clone();
        let (down_id, move_id) = (session_id.to_owned(), session_id.to_owned());
        // The box takes the height its place has left, and the shell is told the rows
        // that fit. The rows are laid over the box so that they never
        // set its height themselves; unseen lines keep it from becoming too short to
        // use.
        let minimum = if place == Place::Pane {
            PANE_ROWS
        } else {
            sovra_core::code::console::MIN_ROWS
        };
        let spacer = v_flex().invisible().children(
            (0..minimum).map(|_| h_flex().child(" ").when_some(pitch, gpui_kit::Styled::h)),
        );
        let body = div()
            .absolute()
            .top(t.space.compact)
            .left(t.space.compact)
            .child(lines);
        let terminal = div()
            .id(place.id("code-console", "pane-console", mark))
            .test_support()
            .role(Role::Terminal)
            .aria_label(
                screen
                    .map(|screen| screen.rows.join("\n").trim_end().to_owned())
                    .unwrap_or_default(),
            )
            .track_focus(&focus)
            .key_context(TERMINAL_KEYS)
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                view.console_key(&key_id, console, event, cx);
            }))
            .on_action(cx.listener({
                let id = session_id.to_owned();
                move |view, _: &TerminalEscape, _, cx| {
                    view.console_named_key(&id, console, "escape", cx);
                }
            }))
            .on_action(cx.listener({
                let id = session_id.to_owned();
                move |view, _: &TerminalTab, _, cx| {
                    view.console_named_key(&id, console, "tab", cx);
                }
            }))
            .on_action(cx.listener({
                let id = session_id.to_owned();
                move |view, _: &TerminalBackTab, _, cx| {
                    view.console_named_key(&id, console, "shift-tab", cx);
                }
            }))
            .on_action(cx.listener({
                let id = session_id.to_owned();
                move |view, _: &TerminalNewLine, _, cx| {
                    view.console_named_key(&id, console, "shift-enter", cx);
                }
            }))
            .on_click(cx.listener(move |_, _, window, cx| window.focus(&click_focus, cx)))
            // Pressing and dragging over the text selects it, to copy.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    window.focus(&down_focus, cx);
                    if let Some(cell) =
                        view.cell_under(&down_id, console, place, event.position, cx)
                    {
                        let panes = cx.default_global::<ConsolePanes>();
                        panes.drag = Some((down_id.clone(), console, cell));
                        panes.selection = None;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    view.drag_selection(&move_id, console, place, event.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.default_global::<ConsolePanes>().drag = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.default_global::<ConsolePanes>().drag = None),
            )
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
                let panes = cx.default_global::<ConsolePanes>();
                let total = panes.wheel + moved;
                let whole = total.trunc();
                panes.wheel = total - whole;
                cx.stop_propagation();
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "a wheel move is a few lines; the value is clamped first"
                )]
                let lines = whole.clamp(-1_000., 1_000.) as i32;
                view.console_scroll(&wheel_id, console, lines, cx);
            }))
            .w_full()
            .min_w_0()
            .relative()
            .overflow_x_scroll()
            .rounded(t.radius.small)
            .bg(t.code_background)
            .p(t.space.compact)
            .font_family(mono)
            .text_size(mono_size);
        // The full-page terminal grows from its least rows and never shrinks below
        // them: a box that hides what overflows would otherwise be squeezed to
        // nothing. The strip under a session is already given a height, and it
        // has to fill that height. A five-row floor taller than the strip left
        // the console's middle outside the page, where scrolling the page could
        // not bring it into view.
        let terminal = if place == Place::Strip {
            terminal.flex_1().min_h_0()
        } else {
            terminal.flex_grow(1.).flex_shrink_0()
        };
        terminal
            .overflow_y_hidden()
            .child(spacer)
            .child(body)
            .child(watch)
            .children(chip)
            .into_any_element()
    }

    fn screen_of(&self, session_id: &str, console: u32, cx: &App) -> Option<ConsoleScreen> {
        let shell = self.shell.upgrade()?;
        let consoles = &shell.read(cx).state.code.consoles;
        consoles.get(session_id)?.get(&console).cloned()
    }

    /// The cell of this terminal's screen under the pointer, once it has been drawn.
    fn cell_under(
        &self,
        session_id: &str,
        console: u32,
        place: Place,
        at: Point<Pixels>,
        cx: &App,
    ) -> Option<(u16, u16)> {
        let screen = self.screen_of(session_id, console, cx)?;
        let metrics = *cx
            .try_global::<ConsolePanes>()?
            .metrics
            .get(&place.key(session_id, console))?;
        Some(cell_at(
            (at.x - metrics.origin.x) / metrics.cell,
            (at.y - metrics.origin.y) / metrics.line,
            screen.cols,
            u16::try_from(screen.rows.len()).unwrap_or(u16::MAX),
        ))
    }

    /// The pointer moved with the button held: everything from the cell pressed on
    /// to the one under it now is selected. A press that never leaves its cell
    /// selects nothing, so a plain click only gives the terminal the keyboard.
    fn drag_selection(
        &mut self,
        session_id: &str,
        console: u32,
        place: Place,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = cx
            .try_global::<ConsolePanes>()
            .and_then(|panes| panes.drag.as_ref())
            .filter(|(id, number, _)| id == session_id && *number == console)
            .map(|(_, _, from)| *from)
        else {
            return;
        };
        let Some(to) = self.cell_under(session_id, console, place, at, cx) else {
            return;
        };
        let Some(screen) = self.screen_of(session_id, console, cx) else {
            return;
        };
        let panes = cx.default_global::<ConsolePanes>();
        if from == to && panes.selection.is_none() {
            return;
        }
        let cells = ConsoleSelection { from, to };
        if panes
            .selection
            .as_ref()
            .is_some_and(|picked| picked.cells == cells)
        {
            return;
        }
        panes.selection = Some(Selected {
            session: session_id.to_owned(),
            console,
            cells,
            text: cells.text(&screen.rows),
            rows: screen.rows,
            copied: false,
        });
        cx.notify();
    }

    /// Puts what is selected in this terminal on the clipboard and says so.
    fn copy_selection(session_id: &str, console: u32, cx: &mut Context<Self>) {
        let Some(picked) = cx
            .default_global::<ConsolePanes>()
            .selection
            .as_mut()
            .filter(|picked| picked.session == session_id && picked.console == console)
        else {
            return;
        };
        picked.copied = true;
        let text = picked.text.clone();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.notify();
    }

    fn back_to_newest(
        session_id: &str,
        console: u32,
        id: impl Into<gpui_kit::ElementId>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let newest_id = session_id.to_owned();
        design::bar_button(id, "Back to newest", IconName::ArrowDown, compact, cx)
            .ghost()
            .tooltip("Back to newest. Typing also returns to the newest output.")
            .on_click(cx.listener(move |view, _, _, cx| {
                view.console_scroll(&newest_id, console, -i32::MAX, cx);
            }))
            .into_any_element()
    }

    /// What stands under a terminal: that earlier output is showing, and how its
    /// shell ended.
    fn terminal_notes(
        session_id: &str,
        console: u32,
        screen: Option<&ConsoleScreen>,
        place: Place,
        mark: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let mut notes = Vec::new();
        if place == Place::Pane && screen.is_some_and(|screen| screen.scrolled > 0) {
            notes.push(
                h_flex()
                    .id(place.id("code-console-earlier", "pane-console-earlier", mark))
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Showing earlier output. Typing returns to the newest.")
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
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
                    .child(Self::back_to_newest(
                        session_id,
                        console,
                        place.id("code-console-newest", "pane-console-newest", mark),
                        false,
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        if let Some(ended) = screen.and_then(|screen| screen.ended.clone()) {
            notes.push(
                div()
                    .id(place.id("code-console-ended", "pane-console-ended", mark))
                    .test_support()
                    .role(Role::Status)
                    .aria_label(ended.clone())
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(ended)
                    .into_any_element(),
            );
        }
        notes
    }

    /// Opens another terminal for this agent as a pane of its own on the Agents
    /// page, and gives it the keyboard once it is there.
    pub(super) fn open_terminal_pane(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.notice = Some("The terminal is used from the computer itself.".into());
            cx.notify();
            return;
        }
        let open = self.consoles_open(session_id, cx);
        if open.len() >= MAX_PER_AGENT {
            return;
        }
        let console = next_number(open);
        let cols = self.console_width();
        let panes = cx.default_global::<ConsolePanes>();
        panes
            .given
            .insert((session_id.to_owned(), console), (cols, PANE_ROWS));
        panes.focus_next = Some((session_id.to_owned(), console));
        self.dispatch(
            CodeCommand::ConsoleOpen {
                session_id: session_id.to_owned(),
                console,
                cols,
                rows: PANE_ROWS,
            },
            cx,
        );
    }

    /// Whether this agent may have one more terminal.
    pub(super) fn may_add_terminal(&self, session_id: &str, cx: &App) -> bool {
        self.consoles_open(session_id, cx).len() < MAX_PER_AGENT
    }

    /// Whether this terminal pane was just asked for and has not been shown yet:
    /// the page brings it into view.
    pub(super) fn terminal_arriving(session_id: &str, console: u32, cx: &App) -> bool {
        cx.try_global::<ConsolePanes>().is_some_and(|panes| {
            panes
                .focus_next
                .as_ref()
                .is_some_and(|(id, number)| id == session_id && *number == console)
        })
    }

    /// The numbers of this agent's terminals, for the Agents page to give each a pane.
    pub(super) fn terminal_panes(&self, session_id: &str, cx: &App) -> Vec<u32> {
        self.consoles_open(session_id, cx)
    }

    /// One of an agent's terminals as a pane of its own on the Agents page: the
    /// person's own shell in that agent's folder, beside the agents at work.
    pub(super) fn terminal_pane(
        &mut self,
        row: &SessionRow,
        console: u32,
        several: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mark = pane_mark(row.number, console);
        let screen = self.terminal_screen(&row.id, console, Place::Pane, cx);
        let focus = self.terminal_focus(&row.id, console, Place::Pane, cx);
        let key = (row.id.clone(), console);
        if screen.is_some()
            && cx
                .try_global::<ConsolePanes>()
                .is_some_and(|panes| panes.focus_next.as_ref() == Some(&key))
        {
            cx.default_global::<ConsolePanes>().focus_next = None;
            // After this frame, when the pane is on the page to take the keyboard.
            let focus = focus.clone();
            cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        }
        let name = if several {
            format!("Terminal {console} · {}", row.title)
        } else {
            format!("Terminal · {}", row.title)
        };
        let ended = screen.as_ref().is_some_and(|screen| screen.ended.is_some());
        let program = screen
            .as_ref()
            .map(|screen| screen.title.clone())
            .filter(|title| !title.is_empty());
        let again_id = row.id.clone();
        let end_id = row.id.clone();
        let header = h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(name.clone()),
            )
            .children(ended.then(|| {
                design::button(("pane-console-again", mark), "Start again", cx)
                    .small()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.close_console(&again_id, console, cx);
                        let cols = view.console_width();
                        let panes = cx.default_global::<ConsolePanes>();
                        panes
                            .given
                            .insert((again_id.clone(), console), (cols, PANE_ROWS));
                        panes.focus_next = Some((again_id.clone(), console));
                        view.dispatch(
                            CodeCommand::ConsoleOpen {
                                session_id: again_id.clone(),
                                console,
                                cols,
                                rows: PANE_ROWS,
                            },
                            cx,
                        );
                    }))
            }))
            .child(
                design::button(("pane-console-end", mark), "End", cx)
                    .small()
                    .ghost()
                    .accessibility_label(format!("End {name} and its shell"))
                    .tooltip("Closes this terminal and stops what runs in it.")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.close_console(&end_id, console, cx);
                    })),
            );
        let within = focus.contains_focused(window, cx);
        v_flex()
            .id(("code-terminal-pane", mark))
            .test_support()
            .role(Role::Group)
            .aria_label(name)
            .flex_1()
            .min_w_0()
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.card)
            .border_1()
            .border_color(if within {
                cx.theme().ring
            } else {
                design::unseen()
            })
            .sovra_surface(Surface::Subtle, cx)
            .child(header)
            .children(
                program.map(|program| agents::caption(program, cx).flex_shrink_0().truncate()),
            )
            .child(self.terminal_box(&row.id, console, screen.as_ref(), Place::Pane, mark, cx))
            .children(Self::terminal_notes(
                &row.id,
                console,
                screen.as_ref(),
                Place::Pane,
                mark,
                cx,
            ))
            .into_any_element()
    }
    /// The columns and rows a provider terminal starts with.
    pub(super) fn provider_size(&self) -> (u16, u16) {
        (self.console_width(), PANE_ROWS)
    }

    /// Gives the keyboard to a provider terminal once it is drawn.
    pub(super) fn focus_provider_console(terminal: String, cx: &mut Context<Self>) {
        cx.default_global::<ConsolePanes>().focus_next = Some((terminal, FIRST));
    }

    /// Closes a provider terminal and stops what runs in it.
    pub(super) fn close_provider_console(&mut self, terminal: &str, cx: &mut Context<Self>) {
        self.close_console(terminal, FIRST, cx);
    }

    /// A provider's own sign-in. Give it a unique mark to
    /// keep its controls apart from shells in the managed agents' panes.
    pub(super) fn provider_console(
        &mut self,
        terminal: &str,
        mark: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let screen = self.terminal_screen(terminal, FIRST, Place::Pane, cx);
        let focus = self.terminal_focus(terminal, FIRST, Place::Pane, cx);
        let key = (terminal.to_owned(), FIRST);
        if screen.is_some()
            && cx
                .try_global::<ConsolePanes>()
                .is_some_and(|panes| panes.focus_next.as_ref() == Some(&key))
        {
            cx.default_global::<ConsolePanes>().focus_next = None;
            cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        }
        let mut parts =
            vec![self.terminal_box(terminal, FIRST, screen.as_ref(), Place::Pane, mark, cx)];
        parts.extend(Self::terminal_notes(
            terminal,
            FIRST,
            screen.as_ref(),
            Place::Pane,
            mark,
            cx,
        ));
        parts
    }
}
