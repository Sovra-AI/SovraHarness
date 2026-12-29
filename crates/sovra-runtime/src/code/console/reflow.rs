//! Keep completed shell output readable across width changes. vt100 normally
//! truncates the right edge of every row when the terminal narrows.

use super::{ConsoleColor, ConsoleStyle, Parser, size, style};
use std::fmt::Write as _;

pub(super) fn resize(parser: &mut Parser, rows: u16, cols: u16) {
    if parser.screen().size() == (size(rows), size(cols)) {
        return;
    }
    // The parser returns to the prompt on every resize. Keep the first
    // visible history line anchored as rows move into or out of the grid.
    let screen = parser.screen();
    let reading = (screen.scrollback() > 0).then(|| {
        let first = screen.scrollback_len() - screen.scrollback();
        let pushed = usize::from((screen.cursor_position().0 + 1).saturating_sub(rows));
        (first, screen.scrollback() + pushed)
    });
    parser.screen_mut().set_scrollback(0);
    if let Some(grid) = reflow(parser.screen(), cols) {
        // Move the existing grid, including scrollback and input modes, to a
        // temporary decoder. A partial escape or UTF-8 sequence in the live
        // decoder must stay intact. Nothing is sent to the PTY or callbacks.
        let mut display = vt100::Parser::new(size(1), size(1), 0);
        std::mem::swap(parser.screen_mut(), display.screen_mut());
        display.set_size(display.screen().size().0, size(cols));
        display.process(grid.as_bytes());
        std::mem::swap(parser.screen_mut(), display.screen_mut());
    }
    parser.set_size(size(rows), size(cols));
    if let Some((first, offset)) = reading {
        let screen = parser.screen_mut();
        let history = screen.scrollback_len();
        // At capacity, adding a line also evicts one at the top.
        let offset = if history == screen.scrollback_capacity() {
            offset
        } else {
            history.saturating_sub(first)
        };
        screen.set_scrollback(offset);
    }
}

/// Only rewrap completed lines above a single, unobstructed prompt. Leave
/// full-screen programs, wrapped input and cursor-addressed layouts alone.
fn reflow(screen: &vt100::Screen, cols: u16) -> Option<String> {
    let (height, width) = screen.size();
    let (line, col) = screen.cursor_position();
    if cols == width.get()
        || line == 0
        || col >= cols
        || screen.alternate_screen()
        || screen.hide_cursor()
        || screen.row_wrapped(line - 1)
        || screen.mouse_protocol_mode() != vt100::MouseProtocolMode::None
    {
        return None;
    }
    let text_past = |row, first| {
        (first..width.get()).any(|x| {
            screen
                .cell(row, x)
                .is_some_and(|cell| cell.has_contents() || cell.is_wide_continuation())
        })
    };
    if !(0..line).any(|row| screen.row_wrapped(row) || text_past(row, cols))
        || text_past(line, cols)
        || (line + 1..height.get()).any(|row| text_past(row, 0))
    {
        return None;
    }
    // vt100's formatted rows include absolute cursor moves for gaps like
    // tabs. Render decoded cells with real spaces so those gaps wrap too.
    let mut grid = String::from("\x1b[0m\x1b[H\x1b[2J");
    let mut previous = ConsoleStyle::default();
    for row in 0..=line {
        if row > 0 && !screen.row_wrapped(row - 1) {
            grid.push_str("\r\n");
        }
        let Some(end) = (0..width.get()).rfind(|&x| {
            screen.cell(row, x).is_some_and(|c| {
                c.has_contents() || c.bgcolor() != vt100::Color::Default || c.inverse()
            })
        }) else {
            continue;
        };
        for x in 0..=end {
            let cell = screen.cell(row, x)?;
            if cell.is_wide_continuation() {
                continue;
            }
            let current = style(cell);
            if previous != current {
                paint(&mut grid, current);
                previous = current;
            }
            if !cell.has_contents() {
                grid.push(' ');
            } else if cell.contents().chars().any(char::is_control) {
                return None;
            } else {
                grid.push_str(cell.contents());
            }
        }
    }
    let _ = write!(grid, "\x1b[{}G{}", col + 1, screen.attributes_formatted());
    Some(grid)
}

fn paint(grid: &mut String, style: ConsoleStyle) {
    grid.push_str("\x1b[0");
    for (active, code) in [
        (style.bold, ";1"),
        (style.dim, ";2"),
        (style.italic, ";3"),
        (style.underline, ";4"),
        (style.inverse, ";7"),
    ] {
        if active {
            grid.push_str(code);
        }
    }
    for (kind, color) in [(38, style.fg), (48, style.bg)] {
        match color {
            ConsoleColor::Default => {}
            ConsoleColor::Indexed(n) => {
                let _ = write!(grid, ";{kind};5;{n}");
            }
            ConsoleColor::Rgb(r, g, b) => {
                let _ = write!(grid, ";{kind};2;{r};{g};{b}");
            }
        }
    }
    grid.push('m');
}
