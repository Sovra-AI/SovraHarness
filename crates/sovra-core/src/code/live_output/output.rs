//! Reading what a program prints: the plain lines, and the addresses in them.
//!
//! The bytes come as the terminal gets them, in pieces of any size, with colours,
//! links and cursor movements inside. A tool may colour the port alone
//! (`http://localhost:␛[1m5173␛[22m/`, Vite), so the codes are taken out before a line
//! is read, and a piece can end in the middle of a code, a character or a port.

use std::collections::VecDeque;

use super::{PageAddress, one_line};

/// The longest line read; the rest of a longer one is skipped.
const MAX_LINE_BYTES: usize = 8 * 1024;
/// The longest control sequence waited for before reading goes on as text.
const MAX_SEQUENCE_BYTES: usize = 4 * 1024;
/// How many of the last lines are kept to show.
const KEPT_LINES: usize = 40;
const MAX_KEPT_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Reading {
    #[default]
    Text,
    /// After `ESC`.
    Escape,
    /// `ESC (` and the like: one more byte belongs to it.
    Charset,
    /// `ESC [ …`, up to its last letter.
    Csi,
    /// `ESC ] …`: a window title or a link target, up to `BEL` or `ESC \`.
    Osc,
    /// `ESC` inside [`Self::Osc`].
    OscEscape,
}

/// Turns a program's raw output into plain lines and finds the pages it names.
#[derive(Debug, Default)]
pub struct OutputReader {
    reading: Reading,
    sequence: usize,
    /// The parameters of the control sequence being read.
    parameters: Vec<u8>,
    line: Vec<u8>,
    /// A carriage return was read: a new line follows, or the line is written over.
    returned: bool,
    kept: VecDeque<String>,
}

impl OutputReader {
    /// Reads the next piece, and answers with the pages named in it, in order. The
    /// same page can come again; a line still being printed is read as far as it is
    /// certain.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<PageAddress> {
        let mut found = Vec::new();
        for &byte in bytes {
            self.byte(byte, &mut found);
        }
        if !self.line.is_empty() && self.reading == Reading::Text {
            read_line(&String::from_utf8_lossy(&self.line), false, &mut found);
        }
        found
    }

    /// Reads what is left as a whole line: nothing more is coming.
    pub fn finish(&mut self) -> Vec<PageAddress> {
        let mut found = Vec::new();
        self.end_line(true, &mut found);
        found
    }

    /// The last lines printed, oldest first, plain and without empty ones.
    pub fn last_lines(&self) -> Vec<String> {
        let current = shown(&self.line);
        self.kept.iter().cloned().chain(current).collect()
    }

    /// The last thing printed.
    pub fn last_line(&self) -> Option<String> {
        shown(&self.line).or_else(|| self.kept.back().cloned())
    }

    fn byte(&mut self, byte: u8, found: &mut Vec<PageAddress>) {
        match self.reading {
            Reading::Text => self.text(byte, found),
            Reading::Escape => {
                self.sequence = 0;
                self.parameters.clear();
                self.reading = match byte {
                    b'[' => Reading::Csi,
                    // `P`, `X`, `^` and `_` carry text for a terminal, not a person.
                    b']' | b'P' | b'X' | b'^' | b'_' => Reading::Osc,
                    b'(' | b')' | b'*' | b'+' | b'#' | b'%' | b' ' => Reading::Charset,
                    _ => Reading::Text,
                };
            }
            Reading::Charset => self.reading = Reading::Text,
            Reading::Csi => match byte {
                0x40..=0x7e => {
                    self.reading = Reading::Text;
                    self.moved(byte, found);
                }
                0x1b => self.reading = Reading::Escape,
                // Not a sequence after all.
                b'\n' | b'\r' => {
                    self.reading = Reading::Text;
                    self.text(byte, found);
                }
                _ => {
                    self.parameters.push(byte);
                    self.longer();
                }
            },
            Reading::Osc => match byte {
                0x07 => self.reading = Reading::Text,
                0x1b => self.reading = Reading::OscEscape,
                _ => self.longer(),
            },
            Reading::OscEscape => {
                self.reading = Reading::Text;
                if byte != b'\\' {
                    // A new sequence began before the last one was closed.
                    self.reading = Reading::Escape;
                    self.byte(byte, found);
                }
            }
        }
    }

    fn longer(&mut self) {
        self.sequence += 1;
        if self.sequence > MAX_SEQUENCE_BYTES {
            self.reading = Reading::Text;
        }
    }

    fn text(&mut self, byte: u8, found: &mut Vec<PageAddress>) {
        if byte == b'\n' {
            self.end_line(true, found);
            return;
        }
        if byte == b'\r' {
            self.returned = true;
            return;
        }
        if byte == 0x1b {
            self.reading = Reading::Escape;
            return;
        }
        if self.returned {
            // Progress written over itself: read it, and keep only what replaces it.
            self.end_line(false, found);
        }
        match byte {
            0x08 => {
                self.line.pop();
            }
            b'\t' => self.push(b' '),
            0x00..=0x1f | 0x7f => {}
            _ => self.push(byte),
        }
    }

    fn push(&mut self, byte: u8) {
        if self.line.len() < MAX_LINE_BYTES {
            self.line.push(byte);
        }
    }

    /// What a cursor movement means for the line: another line, a gap, or the same
    /// place again.
    fn moved(&mut self, last: u8, found: &mut Vec<PageAddress>) {
        match last {
            b'A' | b'B' | b'E' | b'F' | b'H' | b'J' | b'd' | b'f' => self.end_line(true, found),
            b'C' => self.push(b' '),
            b'G' => self.end_line(false, found),
            b'K' if self.parameters == b"2" => self.end_line(false, found),
            _ => {}
        }
    }

    fn end_line(&mut self, keep: bool, found: &mut Vec<PageAddress>) {
        self.returned = false;
        if self.line.is_empty() {
            return;
        }
        let line = std::mem::take(&mut self.line);
        read_line(&String::from_utf8_lossy(&line), true, found);
        if keep && let Some(line) = shown(&line) {
            self.kept.push_back(line);
            if self.kept.len() > KEPT_LINES {
                self.kept.pop_front();
            }
        }
    }
}

/// A line as it is shown; `None` when there is nothing to read in it (an empty line, a
/// rule, a spinner).
fn shown(line: &[u8]) -> Option<String> {
    let line = String::from_utf8_lossy(line);
    line.chars()
        .any(char::is_alphanumeric)
        .then(|| one_line(&line, MAX_KEPT_CHARS))
}

/// The pages named in a text that is all there: a helper's answer, or the output of a
/// command it ran.
pub fn addresses_in(text: &str) -> Vec<PageAddress> {
    if text.contains('\u{1b}') {
        let mut reader = OutputReader::default();
        let mut found = reader.feed(text.as_bytes());
        found.extend(reader.finish());
        return once(found);
    }
    let mut found = Vec::new();
    for line in text.lines() {
        let end = line
            .char_indices()
            .map(|(at, c)| at + c.len_utf8())
            .take_while(|end| *end <= MAX_LINE_BYTES)
            .last()
            .unwrap_or(0);
        let before = found.len();
        read_line(&line[..end], true, &mut found);
        // "Open localhost:5173 in your browser."
        if found.len() == before {
            read_bare(&line[..end], &mut found);
        }
    }
    once(found)
}

fn once(found: Vec<PageAddress>) -> Vec<PageAddress> {
    let mut once: Vec<PageAddress> = Vec::new();
    for address in found {
        if !once.contains(&address) {
            once.push(address);
        }
    }
    once
}

/// Lines that name an address because something is wrong with it.
fn complains(lower: &str) -> bool {
    [
        "in use",
        "eaddrinuse",
        "econnrefused",
        "already running",
        "already something running",
        "proxy error",
        "failed to proxy",
        "error when starting",
    ]
    .iter()
    .any(|words| lower.contains(words))
}

/// Finds the pages named in one line. In a line that is not `whole` yet, an address at
/// its end is left for later: its port may go on.
fn read_line(line: &str, whole: bool, found: &mut Vec<PageAddress>) {
    let lower = line.to_ascii_lowercase();
    if complains(&lower) {
        return;
    }
    let mut named = false;
    let mut from = 0;
    while let Some(at) = lower[from..].find("http").map(|at| from + at) {
        from = at + 4;
        if !(lower[from..].starts_with("://") || lower[from..].starts_with("s://")) {
            continue;
        }
        // `xhttp://` is a part of something else.
        if line[..at].ends_with(|c: char| c.is_ascii_alphanumeric()) {
            continue;
        }
        named = true;
        let rest = &line[at..];
        let end = rest.find(ends_address).unwrap_or(rest.len());
        from = at + end.max(4);
        if end == rest.len() && !whole {
            break;
        }
        if let Some(address) = PageAddress::parse(trimmed(&rest[..end])) {
            found.push(address);
        }
    }
    if !named
        && whole
        && let Some(address) = spoken_port(&lower)
    {
        found.push(address);
    }
}

/// Where an address ends in running text: anything a browser would have to encode, or
/// that Markdown and boxes drawn around it use.
fn ends_address(c: char) -> bool {
    !c.is_ascii()
        || c.is_ascii_whitespace()
        || c.is_ascii_control()
        || matches!(
            c,
            '"' | '\'' | '`' | '<' | '>' | '(' | ')' | '{' | '}' | '|' | '\\' | '^' | '*'
        )
}

/// Without the punctuation of the sentence around it. A closing bracket stays only
/// where the host has one (`[::1]`).
fn trimmed(address: &str) -> &str {
    // `[text](address)` puts a bracket straight after a repeated address.
    let host = address.find("://").map_or(0, |at| at + 3);
    let after_host = if address[host..].starts_with('[') {
        address[host..]
            .find(']')
            .map_or(address.len(), |at| host + at + 1)
    } else {
        host
    };
    let end = address[after_host..]
        .find([']', '['])
        .map_or(address.len(), |at| after_host + at);
    address[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '_', '~'])
}

/// `localhost:5173` without a scheme.
fn read_bare(line: &str, found: &mut Vec<PageAddress>) {
    let lower = line.to_ascii_lowercase();
    if complains(&lower) || lower.contains("://") {
        return;
    }
    if let Some(port) = after_host(&lower) {
        found.extend(PageAddress::parse(&format!("http://localhost:{port}/")));
    }
}

const HOSTS: &[&str] = &[
    "localhost:",
    "127.0.0.1:",
    "0.0.0.0:",
    "[::1]:",
    "[::]:",
    ":::",
    "*:",
];

/// The port after a name of this computer, in lower-case text.
fn after_host(lower: &str) -> Option<u16> {
    HOSTS.iter().find_map(|host| {
        lower.match_indices(host).find_map(|(at, _)| {
            let own =
                !lower[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || "-.@:".contains(c));
            own.then(|| port_at(&lower[at + host.len()..])).flatten()
        })
    })
}

/// "Listening on port 3000", "Serving HTTP on 0.0.0.0 port 8000", "ready on :8080": a
/// server that says its port and not its address.
fn spoken_port(lower: &str) -> Option<PageAddress> {
    let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if !says(&["listening", "running", "started", "serving", "ready", "available at"])
        // Other things listen too.
        || says(&[
            "debugger",
            "inspector",
            "ws://",
            "wss://",
            "not running",
            "database",
            "postgres",
            "mysql",
            "redis",
            "mongo",
            "grpc",
        ])
    {
        return None;
    }
    let after_word = || {
        lower.match_indices("port").find_map(|(at, word)| {
            let own = !lower[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
            let rest = lower[at + word.len()..].trim_start_matches([' ', ':', '=', '#']);
            (own && rest.len() < lower.len() - at - word.len())
                .then(|| port_at(rest))
                .flatten()
        })
    };
    let after_colon = || {
        lower
            .match_indices(" :")
            .find_map(|(at, mark)| port_at(&lower[at + mark.len()..]))
    };
    let port = after_host(lower).or_else(after_word).or_else(after_colon)?;
    PageAddress::parse(&format!("http://localhost:{port}/"))
}

/// The port `text` begins with: two to five digits and nothing that goes on.
fn port_at(text: &str) -> Option<u16> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &text[digits..];
    let goes_on = rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        || (rest.starts_with(['.', ',', ':'])
            && rest[1..].starts_with(|c: char| c.is_ascii_digit()));
    ((2..=5).contains(&digits) && !goes_on)
        .then(|| text[..digits].parse().ok())
        .flatten()
        .filter(|port| *port != 0)
}
