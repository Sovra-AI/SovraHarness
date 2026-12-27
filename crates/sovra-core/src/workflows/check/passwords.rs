//! Passwords written into a sentence: "password: hunter2".
//!
//! A key has a shape of its own. A password has none: it can be any word at
//! all. So this goes by the word that stands before it. It looks for a word
//! that names a password, then "=", ":" or "is", then something that is not
//! an ordinary word.
//!
//! A false alarm keeps a person from turning on a workflow that holds no
//! password, so whatever reads as ordinary words passes: "Reset your
//! password: see the guide", "PIN: ask me", "the secret is patience". That
//! means some passwords pass too. No checker knows every password;
//! `docs/workflow-internals.md` lists what this one does not catch.

use super::mid_word;

/// What the word before a value says about the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    /// "password": one word alone after it is taken for one, however plain,
    /// unless it is a word people ordinarily write there.
    Password,
    /// "PIN": digits and nothing else.
    Pin,
    /// "secret": also an ordinary word, so only what looks made up counts,
    /// or what stands right after a "=".
    Secret,
    /// "pass": an ordinary word far more often than not ("pass: 12, fail:
    /// 3"), so only what looks made up counts.
    Pass,
}

const NAMES: [(&str, Named); 16] = [
    ("password", Named::Password),
    ("pass word", Named::Password),
    ("passwd", Named::Password),
    ("pwd", Named::Password),
    ("pw", Named::Password),
    ("passcode", Named::Password),
    ("pass code", Named::Password),
    ("pass-code", Named::Password),
    ("passphrase", Named::Password),
    ("pass phrase", Named::Password),
    ("pass-phrase", Named::Password),
    ("pin", Named::Pin),
    ("pin code", Named::Pin),
    ("pin number", Named::Pin),
    ("secret", Named::Secret),
    ("pass", Named::Pass),
];

/// Each of [`NAMES`] holds one of these.
const IN_EVERY_NAME: [&str; 4] = ["pass", "pw", "pin", "secret"];

/// The fewest letters something must have to look made up.
const MADE_UP_CHARS: usize = 6;
/// The fewest letters of one plain word that is taken for a password, and the
/// fewest digits of a PIN.
const WORD_CHARS: usize = 4;
/// How far past a name the value is looked for. A password is far shorter,
/// and a file of nothing but "pw=" is then still read once and not once for
/// each of them.
const LOOKED_AT_BYTES: usize = 128;

/// Whether `text` holds a password a person wrote after a word that names
/// one. `lowered` is `text` with its ASCII capitals made small.
pub(super) fn holds_a_password(text: &str, lowered: &str) -> bool {
    // Every one of the names has one of these in it, and hardly any text does.
    if !IN_EVERY_NAME.iter().any(|part| lowered.contains(part)) {
        return false;
    }
    NAMES.iter().any(|(name, named)| {
        lowered.match_indices(name).any(|(at, _)| {
            !mid_word(lowered, at)
                && text
                    .get(at + name.len()..)
                    .and_then(Written::after)
                    .is_some_and(|written| written.is_a_password(*named))
        })
    })
}

/// What joins a value to the name before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Joined {
    /// "=", with nothing between it and the value.
    EqualsAtOnce,
    /// "=" and a space.
    Equals,
    Colon,
    /// " is ".
    Is,
}

/// A value written after a name.
#[derive(Debug, Clone, Copy)]
struct Written<'t> {
    joined: Joined,
    /// The value without the quotes around it and the marks that end a
    /// sentence.
    value: &'t str,
    /// Nothing else stands on its line.
    alone: bool,
    /// It was written in quotes.
    quoted: bool,
}

fn is_a_quote(letter: char) -> bool {
    "\"'`\u{201C}\u{201D}\u{2018}\u{2019}\u{AB}\u{BB}".contains(letter)
}

impl<'t> Written<'t> {
    /// The value `rest` gives the name that stands right before it.
    fn after(rest: &'t str) -> Option<Self> {
        let rest = first_bytes(rest, LOOKED_AT_BYTES);
        // The end of a name in quotes or in bold: `"password": …`,
        // `**Password:** …`.
        let rest = rest.trim_start_matches(|letter| letter == '*' || is_a_quote(letter));
        let said = rest.trim_start();
        let (joined, rest) = if said.starts_with(['=', ':']) {
            let value = said.trim_start_matches(['=', ':', '>']);
            let marks = said.len() - value.len();
            let equals = said.get(..marks).is_some_and(|marks| marks.contains('='));
            let at_once = !value.starts_with(char::is_whitespace);
            let joined = match (equals, at_once) {
                (true, true) => Joined::EqualsAtOnce,
                (true, false) => Joined::Equals,
                (false, true | false) => Joined::Colon,
            };
            (joined, value)
        } else if said.len() < rest.len()
            && said
                .get(..2)
                .is_some_and(|word| word.eq_ignore_ascii_case("is"))
        {
            let value = said.get(2..).unwrap_or("");
            if !value.starts_with(|letter: char| letter.is_whitespace() || letter == ':') {
                return None;
            }
            (Joined::Is, value.trim_start_matches(':'))
        } else {
            return None;
        };
        let value = rest.trim_start();
        let gap = rest.len() - value.len();
        let same_line = !rest.get(..gap).is_some_and(|gap| gap.contains('\n'));
        let value = value.trim_start_matches('*').trim_start();
        let (quoted, value) = value
            .strip_prefix(is_a_quote)
            .map_or((false, value), |inside| (true, inside));
        let ends = |letter: char| letter.is_whitespace() || (quoted && is_a_quote(letter));
        let (value, after) = value.split_at(value.find(ends).unwrap_or(value.len()));
        let alone = same_line
            && after
                .split('\n')
                .next()
                .is_none_or(|after| after.trim().is_empty());
        let value = match joined {
            // One thing of several in a web address: `password=…&user=…`.
            Joined::EqualsAtOnce => value.split(['&', ';']).next().unwrap_or(""),
            Joined::Equals | Joined::Colon | Joined::Is => value,
        };
        let value = value.trim_start_matches('(').trim_end_matches(|letter| {
            is_a_quote(letter)
                || ['.', ',', ';', ':', '!', '?', ')', ']', '}', '*'].contains(&letter)
        });
        (!value.is_empty()).then_some(Self {
            joined,
            value,
            alone,
            quoted,
        })
    }

    fn is_a_password(self, named: Named) -> bool {
        let value = self.value;
        if stands_for_one(value) || is_a_place(value) || is_ordinary(value) {
            return false;
        }
        let long_enough = value.chars().count() >= WORD_CHARS;
        let number = long_enough && value.chars().all(|letter| letter.is_ascii_digit());
        match named {
            Named::Password => {
                let one_word = match self.joined {
                    Joined::EqualsAtOnce => true,
                    Joined::Equals | Joined::Colon => self.alone || self.quoted,
                    // "The password is wrong", "The password is here."
                    Joined::Is => self.quoted,
                };
                number || is_made_up(value) || (one_word && long_enough)
            }
            Named::Pin => number,
            Named::Secret => {
                is_made_up(value) || (self.joined == Joined::EqualsAtOnce && long_enough)
            }
            Named::Pass => is_made_up(value),
        }
    }
}

/// The start of `text`, at most `most` bytes of it, ending on a whole letter.
fn first_bytes(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or(text)
}

/// Whether `value` only marks where a password goes: `<password>`,
/// `{{password}}`, `$PASSWORD`, `****`.
fn stands_for_one(value: &str) -> bool {
    let masked = value
        .chars()
        .all(|letter| "xX*\u{2022}\u{25CF}#_-.\u{2026}?".contains(letter));
    let named_in_capitals = value.strip_prefix('$').is_some_and(|name| {
        name.starts_with(['{', '('])
            || name
                .chars()
                .all(|letter| letter.is_ascii_uppercase() || letter == '_')
    });
    masked
        || named_in_capitals
        || value.starts_with(['<', '[', '{'])
        || (value.starts_with('%') && value.ends_with('%'))
}

/// Whether `value` is where something is: a web or email address, or where a
/// file is.
fn is_a_place(value: &str) -> bool {
    let email = value.split_once('@').is_some_and(|(name, place)| {
        let ending = place.rsplit_once('.').map_or("", |(_, ending)| ending);
        !name.is_empty()
            && ending.len() >= 2
            && ending.chars().all(char::is_alphabetic)
            && place
                .chars()
                .all(|letter| letter.is_alphanumeric() || letter == '.' || letter == '-')
    });
    email
        || value.contains("://")
        || ["www.", "/", "~/"]
            .iter()
            .any(|start| value.starts_with(start))
}

/// Whether `value` reads as nothing a person would call a word: letters and
/// digits together, or a mark in the middle of them.
fn is_made_up(value: &str) -> bool {
    let has = |kind: fn(char) -> bool| value.chars().any(kind);
    let (letters, digits) = (
        has(char::is_alphabetic),
        has(|letter| letter.is_ascii_digit()),
    );
    // "@sam" and "#general" name someone and somewhere.
    let marks = value
        .trim_start_matches(['@', '#'])
        .contains(['!', '@', '#', '$', '%', '^', '&', '=', '~', '|', '<', '>']);
    value.chars().count() >= MADE_UP_CHARS
        && ((letters && digits && !is_a_measure(value)) || (marks && (letters || digits)))
}

/// "24-hour", "90-day", "3rd-party": a count and what it counts.
fn is_a_measure(value: &str) -> bool {
    value.split_once('-').is_some_and(|(count, what)| {
        let ending = count.trim_start_matches(|letter: char| letter.is_ascii_digit());
        ending.len() < count.len()
            && ending.len() <= 2
            && what
                .chars()
                .all(|letter| letter.is_alphabetic() || letter == '-')
    })
}

/// Whether `value` is something people ordinarily write after "password:"
/// that is no password: a word about one, or the name of something with a
/// digit in it.
fn is_ordinary(value: &str) -> bool {
    const WORDS: [&str; 78] = [
        "1password",
        "above",
        "again",
        "always",
        "attached",
        "base64",
        "below",
        "blank",
        "changed",
        "changeme",
        "correct",
        "default",
        "done",
        "empty",
        "enclosed",
        "encrypted",
        "example",
        "expired",
        "false",
        "field",
        "forgotten",
        "help",
        "here",
        "hidden",
        "incorrect",
        "input",
        "inside",
        "invalid",
        "later",
        "long",
        "lost",
        "manager",
        "mine",
        "missing",
        "needed",
        "never",
        "none",
        "nothing",
        "null",
        "office365",
        "optional",
        "placeholder",
        "policy",
        "private",
        "protected",
        "redacted",
        "removed",
        "required",
        "reset",
        "right",
        "rules",
        "safe",
        "same",
        "saved",
        "secure",
        "sent",
        "separately",
        "settings",
        "sha256",
        "shared",
        "short",
        "soon",
        "stored",
        "string",
        "strong",
        "text",
        "there",
        "tips",
        "today",
        "todo",
        "tomorrow",
        "true",
        "unchanged",
        "unknown",
        "unset",
        "updated",
        "value",
        "wrong",
    ];
    // Placeholders name what goes there: "your_password_here", "my-secret".
    const NAMED_IN_IT: [&str; 5] = ["password", "passwd", "passcode", "passphrase", "secret"];
    let small: String = value
        .chars()
        .filter(|letter| !['-', '_'].contains(letter))
        .flat_map(char::to_lowercase)
        .collect();
    let only_letters = small.chars().all(char::is_alphabetic);
    WORDS.contains(&small.as_str())
        || (only_letters
            && (small.starts_with("your") || NAMED_IN_IT.iter().any(|name| small.contains(name))))
}

#[cfg(test)]
mod tests {
    use super::super::looks_like_a_secret;
    use super::{IN_EVERY_NAME, NAMES};

    /// A text without any of the parts is not looked at name by name, so a name
    /// without one of them would never be found.
    #[test]
    fn every_name_holds_one_of_the_parts_that_are_looked_for_first() {
        for (name, _) in NAMES {
            assert!(
                IN_EVERY_NAME.iter().any(|part| name.contains(part)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_password_written_after_its_name_is_found() {
        for text in [
            "password=hunter2-Swordfish-99",
            "password: hunter2",
            "Password: hunter2",
            "PASSWORD = hunter2",
            "The password is hunter2.",
            "the wifi password is Tr0ub4dor&3, ask Sam",
            "THE PASSWORD IS HUNTER2",
            "password is: hunter2",
            "Log in as sam with password:hunter2 and carry on",
            "passwd=hunter2",
            "pwd: hunter2",
            "PW: hunter2",
            "passcode: 482913",
            "The passcode is 0000",
            "pass code: 4829",
            "passphrase: correct-horse-battery-9",
            "pass phrase = \"swordfish\"",
            "PIN: 4921",
            "The PIN is 4921.",
            "pin=4921",
            "PIN code: 4921",
            "pin number is 123456",
            "secret=swordfish",
            "client_secret: 4f9a8b7c6d5e",
            "The secret is x9!Tq2#Lm",
            "pass: hunter2",
            // One plain word, where nothing else could be meant.
            "password=swordfish",
            "password: swordfish",
            "Username: sam\nPassword: swordfish\n",
            "the password is \"swordfish\"",
            "password: 'swordfish' (ask Sam if it changes)",
            // In quotes, in bold, on the next line, and among other things.
            "{\"user\": \"sam\", \"password\": \"hunter2\"}",
            "{\"password\":\"swordfish\",\"user\":\"sam\"}",
            "**Password:** hunter2",
            "Password:\nhunter2",
            "https://example.com/login?user=sam&password=sword2fish",
            "MY_PASSWORD=hunter2",
            "wifi-password: hunter2",
            "password => hunter2",
            "password: \u{201C}hunter2\u{201D}",
        ] {
            assert!(looks_like_a_secret(text), "{text}");
        }
    }

    #[test]
    fn ordinary_sentences_about_passwords_pass() {
        for text in [
            "Ask Sam for the password",
            "Reset your password: see the guide",
            "PIN: ask me",
            "the secret is patience",
            "The password is wrong",
            "The password is required.",
            "Password: required",
            "password: (ask Sam)",
            "Forgot your password? Write to help2@example.com",
            "Forgot your password: help2@example.com",
            "Reset password: https://example.com/reset2?lang=en",
            "password is case-sensitive",
            "Your password is 12 characters long",
            "Password: 8 to 64 characters",
            "password: 24-hour reset",
            "The password is in 1Password",
            "password: 1Password",
            "password: base64 text",
            "Passwords: rotate them every 90 days",
            "The password is",
            "password=",
            "password: ",
            "password: ********",
            "password=xxxx-xxxx",
            "password=<password>",
            "password: {{password}}",
            "password=$PASSWORD",
            "password=${WIFI_PASSWORD}",
            "password=%PASSWORD%",
            "password=your_password_here",
            "password: [the password from step 2]",
            "{\"password\":\"\",\"user\":\"sam1234\"}",
            "Password:\nUsername:",
            "Password: @samantha has it",
            "PIN: 4 digits",
            "Your PIN is 4 digits long",
            "Drop the pin: 25.2048,55.2708",
            "The secret is 2000 steps a day",
            "Secret: patience",
            "Secret ingredient: 100% butter",
            "pass: 12, fail: 3",
            "pass=true",
            "The pass is valid until 2026-12-25",
            "bypass=hunter2",
            "shipping: 4000",
            "spin: 5000",
            "compass: north42",
            "What is the password?",
            "Is the password in the safe?",
        ] {
            assert!(!looks_like_a_secret(text), "{text}");
        }
    }

    /// What this does not catch, said in the documents too. A test that
    /// starts to fail here is a rule that got better: move the line up and
    /// correct the documents.
    #[test]
    fn these_passwords_are_known_to_pass() {
        for text in [
            // Nothing joins it to the word, or other words stand between.
            "password hunter2",
            "The password for the guest network is hunter2",
            // A plain word where a sentence could go on.
            "The password is swordfish",
            "password: swordfish, user: sam",
            // Several plain words.
            "passphrase: correct horse battery staple",
            // Another language, and no name at all.
            "Kennwort: hunter2",
            "Use hunter2 to get in",
        ] {
            assert!(!looks_like_a_secret(text), "{text}");
        }
    }

    /// A file of nothing but names and "=" is read in step with its length.
    #[test]
    fn a_text_made_of_names_is_still_read_quickly() {
        for piece in ["pw=<", "password: ", "pin is ", "secret=[", "pass-"] {
            let text = piece.repeat(256 * 1024 / piece.len());
            let started = std::time::Instant::now();
            assert!(!super::holds_a_password(&text, &text), "{piece}");
            let took = started.elapsed();
            assert!(
                took < std::time::Duration::from_secs(10),
                "{piece}: {took:?}"
            );
        }
    }
}
