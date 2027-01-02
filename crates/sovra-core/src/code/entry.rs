//! Whether something typed in the person's own chat belongs in Code, and what it
//! takes there.
//!
//! A person chatting should not need to know Code exists to get there. "Build a
//! website for the club", "I want to start a new coding project", "let's program my
//! Pi" and "take me to the coding page" all go to Code. So does "start a new project
//! on it" right after the chat talked about a Raspberry Pi: the last few messages say
//! what "it" is, and the new project is set up for that board. What is only talk
//! ("how do I start a project?", "I used a Mac to build them both") stays in chat,
//! where the chat helper can still send the person to Code if it sees the need.
//!
//! Pure: the caller passes the words and the earlier messages; nothing is read here.

use super::devices::{DeviceKind, DeviceModel, DeviceTarget, device_model};
use crate::coding::{
    CodingRequest, asks_for_work, classify_coding_request, has_build_request, is_for_workflows,
    is_howto, normalize_request, opens_with_verb, project_folder_name, words,
};
use crate::raspberry_pi::{Family, PiSetup};

/// How many earlier messages are read to work out what "it" or "there" means.
pub const EARLIER_MESSAGES: usize = 6;

/// Where a message typed in chat takes the person in Code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeEntry {
    /// Only to Code ("take me to the coding page"): its Start page, nothing carried.
    Open,
    /// New work: the Start page asks where to save it first.
    NewProject(NewProject),
}

/// New work carried from chat to Code's Start page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProject {
    /// What the helper starts on once the folder is chosen: the person's own words.
    /// `None` when the message only asked to begin ("start a new project on it");
    /// the project then opens ready to be told what to make.
    pub request: Option<String>,
    /// The board the project is for, named in the message or, when the message
    /// points back ("on it"), in the conversation just before it.
    pub device: Option<&'static DeviceModel>,
    /// The folder name suggested for the project.
    pub folder_name: String,
    /// Words stay in the chat, because they can hold what a group shared.
    pub left_out: bool,
}

/// The chat helper's action for what the words alone missed: it understood the
/// person wants to code, so the reply gets an **Open in Code** card.
pub const OPEN_CODE_TOOL_NAME: &str = "open_code";

/// What the chat helper reads about [`OPEN_CODE_TOOL_NAME`].
pub const OPEN_CODE_DESCRIPTION: &str = "Take the person to Code, Sovra's place for coding projects, where they choose a folder and a coding helper works beside the files and can run them on a board. Call it when they want to start, build or change software: a website, an app, a program, a script, or a project for a board such as a Raspberry Pi, Pico, Arduino or ESP32. That includes everyday words and words that point back, such as \"let's start a new project on it\" after talking about their Pi. Put what they want made, in their own words, in request (leave it empty if they have not said yet), and the board's id in board when the project is for one. Sovra opens Code for them straight away, where they choose where to save it. Then tell them in one short sentence that Code is open and they only need to pick where to save it; never ask them to click or press anything to get there. Do not write the project's code in chat as well, and do not call it for questions about code, for learning, or for anything that is not making software.";

/// Longest request an offer carries; the rest stays in the chat.
pub const MAX_OFFER_REQUEST_CHARS: usize = 2_000;

/// An offer to start work in Code, shown as a card on the chat helper's reply. It
/// does nothing until the person presses its button, which goes through the same
/// Start page as a request typed in chat.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CodeOffer {
    /// What to make, in the person's words; empty when they have not said yet.
    #[serde(default)]
    pub request: String,
    /// A [`DeviceModel::id`] when the project is for a board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
}

impl CodeOffer {
    /// The offer as the helper asked for it, made safe to show: the request trimmed
    /// and bounded, the board one Sovra knows. An unknown board is the helper's
    /// mistake to fix, so it is refused with the boards it can use.
    pub fn checked(self) -> Result<Self, String> {
        let request: String = self
            .request
            .chars()
            .filter(|ch| !ch.is_control() || *ch == '\n')
            .collect::<String>()
            .trim()
            .chars()
            .take(MAX_OFFER_REQUEST_CHARS)
            .collect();
        let board = match self.board.as_deref().map(str::trim) {
            None | Some("" | "none") => None,
            Some(id) => Some(
                device_model(id)
                    .ok_or_else(|| {
                        let ids: Vec<&str> = super::DEVICE_MODELS.iter().map(|m| m.id).collect();
                        format!("Unknown board {id:?}. Use one of: {}.", ids.join(", "))
                    })?
                    .id
                    .to_owned(),
            ),
        };
        Ok(Self { request, board })
    }

    /// The new project pressing **Open in Code** starts. The AI wrote the request.
    pub fn project(&self) -> NewProject {
        NewProject::new(
            Some(starting_nothing(&self.request)),
            self.board.as_deref().and_then(device_model),
        )
    }
}

/// `words`, which the person did not type, as a request that starts nothing by itself. In
/// Code `!name` in front runs a command and `/name` a shortcut, and `@name` uses a skill.
/// In backticks each of them is only a word.
pub fn starting_nothing(words: &str) -> String {
    let mut said = String::with_capacity(words.len());
    let mut in_front = true;
    for part in words.split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        if word.starts_with('@') || (in_front && word.starts_with(['/', '!'])) {
            said.extend(["`", word, "`", &part[word.len()..]]);
        } else {
            said.push_str(part);
        }
        in_front &= word.is_empty();
    }
    said
}

impl NewProject {
    /// New work with its folder name: taken from the request when there is one,
    /// otherwise from the board (`raspberry-pi-project`). Blank requests count as none.
    pub fn new(request: Option<String>, device: Option<&'static DeviceModel>) -> Self {
        let request = request
            .map(|request| request.trim().to_owned())
            .filter(|request| !request.is_empty());
        let folder_name = match (&request, device) {
            (Some(request), _) => project_folder_name(request),
            (None, Some(device)) => format!("{}-project", device.id),
            (None, None) => project_folder_name(""),
        };
        Self {
            request,
            device,
            folder_name,
            left_out: false,
        }
    }
}

/// Where `prompt` takes the person, given the conversation before it (oldest
/// first; only the last [`EARLIER_MESSAGES`] are read). `None` keeps it in chat.
///
/// Nothing moves while the coding helper is switched off, and a shortcut keeps its
/// own meaning (`/coding` still writes in chat).
pub fn code_entry(prompt: &str, earlier: &[&str], coding_enabled: bool) -> Option<CodeEntry> {
    if !coding_enabled || prompt.trim_start().starts_with('/') {
        return None;
    }
    let text = normalize_request(prompt);
    if text.is_empty() || is_for_workflows(&text) {
        return None;
    }
    let recent = &earlier[earlier.len().saturating_sub(EARLIER_MESSAGES)..];
    let named = device_named(&text);
    let build = classify_coding_request(prompt) == CodingRequest::Build;
    // "How do I start a project?" asks for an answer, not a project.
    let only_howto = is_howto(&text) && !has_build_request(&text);
    let asks = !only_howto && asks_for_work(&text);
    let project = asks && starts_project(&text);
    // "Build something on my Raspberry Pi": making, for a board, is coding.
    let for_board = named.is_some()
        && words(&text)
            .any(|word| matches!(word, "build" | "program" | "code" | "develop" | "write"));
    // "Take me to the coding page" names coding but only asks to go there.
    let activity = asks && !goes_to_code(&text) && (codes_something(&text) || for_board);
    let device = named.or_else(|| {
        // An unqualified "new project" right after talk of a board is for that board.
        let bare_project = project && !names_coding(&text);
        (points_back(&text) || bare_project)
            .then(|| board_before(recent))
            .flatten()
    });
    let about_code = || {
        recent
            .iter()
            .any(|message| talks_about_code(&normalize_request(message)))
    };
    // "A new project" alone might be a garden plan; code, a board, or a conversation
    // about either says it is one for Code.
    let project = project && (names_coding(&text) || device.is_some() || about_code());
    if build || project || activity {
        let request = (build || has_substance(&text)).then(|| prompt.to_owned());
        return Some(CodeEntry::NewProject(NewProject::new(request, device)));
    }
    goes_to_code(&text).then_some(CodeEntry::Open)
}

/// `/code <words>`: always new work, with its board found as [`code_entry`] finds
/// it. "/code start a project on it" after talk of a Pi is a project for that Pi,
/// waiting to be told what to make.
pub fn shortcut_project(request: &str, earlier: &[&str]) -> NewProject {
    let text = normalize_request(request);
    let recent = &earlier[earlier.len().saturating_sub(EARLIER_MESSAGES)..];
    let device =
        device_named(&text).or_else(|| points_back(&text).then(|| board_before(recent)).flatten());
    NewProject::new(has_substance(&text).then(|| request.to_owned()), device)
}

/// The newest board the conversation named.
fn board_before(recent: &[&str]) -> Option<&'static DeviceModel> {
    recent
        .iter()
        .rev()
        .find_map(|message| device_named(&normalize_request(message)))
}

/// The board family a message names, if any: "my Raspberry Pi", "the Pi 5",
/// "an ESP32", "the Arduino".
pub fn device_named(text: &str) -> Option<&'static DeviceModel> {
    let words: Vec<&str> = words(text).collect();
    let after = |index: usize| words.get(index + 1).copied().unwrap_or("");
    let before = |index: usize| {
        index
            .checked_sub(1)
            .and_then(|i| words.get(i))
            .copied()
            .unwrap_or("")
    };
    let id = words.iter().enumerate().find_map(|(index, &word)| {
        Some(match word {
            "pico" => "raspberry-pi-pico",
            "esp32" | "esp8266" => "esp32",
            "arduino" | "arduinos" => "arduino",
            "beaglebone" => "beaglebone-black",
            "beagleboard" | "beagleplay" => "beagleboard",
            "jetson" => "jetson",
            "radxa" => "orange-pi",
            "pi" if matches!(before(index), "orange" | "rock") => "orange-pi",
            "pi" if after(index) == "pico" => return None,
            "raspberry" | "rpi" | "raspi" | "raspberrypi" => {
                if after(index) == "pi" && words.get(index + 2) == Some(&"pico") {
                    "raspberry-pi-pico"
                } else {
                    "raspberry-pi"
                }
            }
            // "pi" alone is a number as often as a board: only "my Pi", "the Pi 5".
            "pi" if matches!(
                before(index),
                "my" | "the" | "a" | "your" | "this" | "that" | "our" | "new"
            ) || matches!(
                after(index),
                "zero" | "2" | "3" | "4" | "5" | "400" | "500" | "board" | "computer"
            ) =>
            {
                "raspberry-pi"
            }
            _ => return None,
        })
    })?;
    device_model(id)
}

/// Whether the message points back at something the conversation named: "on it",
/// "for that", "on there", "on the board".
fn points_back(text: &str) -> bool {
    let words: Vec<&str> = words(text).collect();
    words.windows(2).any(|pair| {
        matches!(
            pair[0],
            "on" | "onto" | "for" | "to" | "with" | "using" | "into"
        ) && matches!(pair[1], "it" | "that" | "this" | "there" | "them")
    }) || words.windows(2).any(|pair| {
        matches!(pair[0], "the" | "that" | "this" | "same")
            && matches!(pair[1], "board" | "device" | "computer" | "machine")
    })
}

/// Whether the message asks to begin a project: a word for one and a word for
/// starting it ("start a new project", "set up a repo", "I want a new codebase").
fn starts_project(text: &str) -> bool {
    const NOUNS: &[&str] = &["project", "repo", "repository", "codebase"];
    const STARTS: &[&str] = &[
        "start", "starting", "begin", "create", "make", "set", "setup", "kick", "spin", "new",
        "build", "scaffold", "init", "fresh",
    ];
    // A plan or report about a project is a document, not a project.
    const NOT_WORK: &[&str] = &[
        "plan",
        "report",
        "proposal",
        "meeting",
        "budget",
        "timeline",
        "summary",
        "status",
        "manager",
        "management",
        "brief",
        "update",
    ];
    let words: Vec<&str> = words(text).collect();
    let noun = words.iter().enumerate().any(|(index, word)| {
        NOUNS.contains(word)
            && !words
                .get(index + 1)
                .is_some_and(|next| NOT_WORK.contains(next))
    });
    noun && words.iter().any(|word| STARTS.contains(word))
}

/// Whether the message asks to write code itself: "start coding", "let's code",
/// "write some code for it", "program my Arduino".
fn codes_something(text: &str) -> bool {
    const LEARNING: &[&str] = &[
        "learn",
        "learning",
        "explain",
        "teach",
        "understand",
        "about",
        "tips",
        "advice",
        "course",
        "courses",
        "book",
        "books",
        "career",
        "job",
        "jobs",
    ];
    let words: Vec<&str> = words(text).collect();
    if words.iter().any(|word| LEARNING.contains(word)) {
        return false;
    }
    let writes_code = words
        .windows(2)
        .any(|pair| pair[0] == "write" && matches!(pair[1], "code" | "some"))
        && words.contains(&"code");
    words.contains(&"coding")
        || writes_code
        || text
            .split(['.', '!', '?', ';', ':', ','])
            .any(|sentence| opens_with_verb(sentence, &["code", "program"]))
}

/// Whether the message names coding itself ("a new coding project", "a Python repo").
fn names_coding(text: &str) -> bool {
    const CODING: &[&str] = &[
        "coding",
        "code",
        "software",
        "programming",
        "program",
        "developer",
        "dev",
        "python",
        "javascript",
        "typescript",
        "rust",
        "node",
        "react",
        "swift",
        "kotlin",
        "java",
        "golang",
        "repo",
        "repository",
        "codebase",
        "app",
        "website",
        "game",
        "bot",
        "api",
    ];
    words(text).any(|word| CODING.contains(&word))
}

/// Whether an earlier message was about code or a board, so a bare "new project"
/// after it is one for Code.
fn talks_about_code(text: &str) -> bool {
    device_named(text).is_some()
        || words(text).any(|word| {
            matches!(
                word,
                "coding"
                    | "programming"
                    | "codebase"
                    | "repo"
                    | "repository"
                    | "python"
                    | "javascript"
                    | "typescript"
                    | "rust"
                    | "ssh"
                    | "compile"
                    | "gpio"
            )
        })
}

/// Whether the message only asks to go to Code ("take me to the coding page",
/// "open Code", "switch to the code tab").
fn goes_to_code(text: &str) -> bool {
    const PLACES: &[&str] = &[
        "tab",
        "page",
        "place",
        "area",
        "workspace",
        "section",
        "screen",
        "editor",
        "side",
        "bit",
        "mode",
        "view",
    ];
    const MOVES: &[&str] = &[
        "open", "go", "switch", "take", "bring", "jump", "head", "move", "show", "get", "back",
    ];
    let words: Vec<&str> = words(text).collect();
    let moves = words.iter().any(|word| MOVES.contains(word));
    let named_place = words
        .windows(2)
        .any(|pair| matches!(pair[0], "code" | "coding") && PLACES.contains(&pair[1]));
    // "open code", "go to code": short, and Code is the last word.
    let short = words.len() <= 5 && matches!(words.last(), Some(&"code" | &"coding"));
    moves && (named_place || short) && opens_with_any_move(text, MOVES)
}

fn opens_with_any_move(text: &str, moves: &[&str]) -> bool {
    // "I want to go to the coding page" and "can you open the code tab" count too.
    asks_for_work(text)
        || text
            .split(['.', '!', '?', ';', ':', ','])
            .any(|sentence| opens_with_verb(sentence, moves))
}

/// Whether the message says what to make, beyond asking to begin: "start a project
/// on my Pi that waters the plants" does, "start a new project on it" does not.
fn has_substance(text: &str) -> bool {
    // Words that only ask to begin, point back, or are politeness.
    const EMPTY: &[&str] = &[
        "a",
        "an",
        "the",
        "i",
        "we",
        "you",
        "me",
        "us",
        "my",
        "our",
        "your",
        "to",
        "on",
        "onto",
        "in",
        "into",
        "for",
        "with",
        "using",
        "it",
        "this",
        "that",
        "there",
        "them",
        "one",
        "and",
        "so",
        "now",
        "ok",
        "okay",
        "hey",
        "hi",
        "please",
        "pls",
        "can",
        "could",
        "would",
        "will",
        "shall",
        "want",
        "wanna",
        "need",
        "like",
        "love",
        "let",
        "lets",
        "s",
        "d",
        "ll",
        "m",
        "re",
        "ve",
        "going",
        "gonna",
        "do",
        "some",
        "get",
        "start",
        "starting",
        "begin",
        "new",
        "fresh",
        "project",
        "repo",
        "repository",
        "codebase",
        "coding",
        "code",
        "software",
        "programming",
        "program",
        "set",
        "setup",
        "up",
        "kick",
        "off",
        "spin",
        "make",
        "create",
        "build",
        "board",
        "device",
        "computer",
        "machine",
        "same",
        "time",
        "is",
        "id",
        "im",
        "think",
        "maybe",
        "actually",
        "just",
        "really",
        "too",
        "also",
        "then",
        "next",
        "go",
        "ahead",
        "right",
        "yes",
        "yeah",
        "sure",
        "great",
        "cool",
        "thanks",
        "thank",
        "raspberry",
        "pi",
        "rpi",
        "raspi",
        "pico",
        "arduino",
        "esp32",
        "esp8266",
        "jetson",
        "beaglebone",
        "beagleboard",
        "beagleplay",
        "orange",
        "rock",
        "radxa",
        "zero",
        "2",
        "3",
        "4",
        "5",
        "400",
        "500",
        "sovra",
    ];
    words(text).any(|word| !EMPTY.contains(&word))
}

/// The board a project carried from chat starts with.
///
/// For a Raspberry Pi, the one this chat is about (`bound`) or, failing that, the
/// only paired one of the same kind gives its real address and exact model. Any
/// other board starts at its usual address, which the person can change under More.
pub fn device_target(
    model: &'static DeviceModel,
    bound: Option<&PiSetup>,
    paired: &[PiSetup],
) -> DeviceTarget {
    let pico = match model.id {
        "raspberry-pi" => Some(false),
        "raspberry-pi-pico" => Some(true),
        _ => None,
    };
    let fits = |setup: &&PiSetup| {
        crate::raspberry_pi::board(&setup.board_id)
            .is_some_and(|board| Some(board.family == Family::Pico) == pico)
    };
    let only = || {
        let mut fitting = paired.iter().filter(fits);
        match (fitting.next(), fitting.next()) {
            (Some(setup), None) => Some(setup),
            _ => None,
        }
    };
    let setup = pico.and_then(|_| bound.filter(fits).or_else(only));
    let address = match setup {
        Some(setup) if !setup.host.is_empty() => {
            if setup.user.is_empty() {
                setup.host.clone()
            } else {
                format!("{}@{}", setup.user, setup.host)
            }
        }
        _ if model.kind == DeviceKind::Linux => model.address_hint.to_owned(),
        _ => String::new(),
    };
    DeviceTarget {
        model: model.id.to_owned(),
        address,
        board: setup.map(|setup| setup.board_id.clone()),
    }
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
