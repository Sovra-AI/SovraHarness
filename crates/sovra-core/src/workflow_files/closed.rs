//! The folders no workflow may be pointed at, and the words that say so.
//!
//! A file step does not ask each time, so the choice of a folder is the whole
//! permission. Some folders are never a sensible choice: the ones that hold
//! passwords and keys, a browser's sign-ins or the programs that start by
//! themselves, the ones the computer keeps its own settings in, and Sovra's
//! own. A home folder holds most of these, so it is closed as a whole, and so
//! is any other folder that has a closed one inside it.
//!
//! The names auto mode refuses are used here too, so that one list decides
//! what holds a password for both.
//!
//! Nothing here opens anything. Whoever carries the file actions out finds
//! out where a folder really is, and asks here what is kept there.

use std::path::PathBuf;

use crate::code::secret_name;
use crate::terminal::HostOs;

/// What a closed folder holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// Sovra's own files.
    SovrasOwn,
    /// Passwords, keys and sign-ins of programs.
    Keys,
    /// A browser's profile, with the sign-ins it remembers.
    Browser,
    /// Programs that start by themselves. A file put there is run.
    StartsByItself,
    /// What the computer itself runs by.
    System,
}

impl Closed {
    /// Why the folder, or a folder inside it, cannot be used.
    pub const fn words(self) -> &'static str {
        match self {
            Self::SovrasOwn => {
                "Sovra keeps its own files there, so a workflow cannot use that folder."
            }
            Self::Keys => {
                "Passwords and keys are kept there, so a workflow cannot use that folder."
            }
            Self::Browser => {
                "A browser keeps your sign-ins there, so a workflow cannot use that folder."
            }
            Self::StartsByItself => {
                "Programs that start by themselves are kept there, so a workflow cannot use \
                 that folder."
            }
            Self::System => {
                "This computer keeps its own settings there, so a workflow cannot use that \
                 folder."
            }
        }
    }

    /// Why a folder that has such a folder somewhere inside it cannot be
    /// used, and what to do instead.
    pub const fn words_for_what_holds_it(self) -> &'static str {
        match self {
            Self::SovrasOwn => {
                "Sovra keeps its own files in a folder inside that one, so a workflow cannot \
                 use it. Pick a different folder inside it."
            }
            Self::Keys => {
                "Passwords and keys are kept in a folder inside that one, so a workflow cannot \
                 use it. Pick a different folder inside it."
            }
            Self::Browser => {
                "A browser keeps your sign-ins in a folder inside that one, so a workflow \
                 cannot use it. Pick a different folder inside it."
            }
            Self::StartsByItself => {
                "Programs that start by themselves are kept in a folder inside that one, so a \
                 workflow cannot use it. Pick a different folder inside it."
            }
            Self::System => {
                "This computer keeps its own settings in a folder inside that one, so a \
                 workflow cannot use it. Pick a different folder inside it."
            }
        }
    }
}

/// Why the home folder itself cannot be used.
pub const THE_HOME_FOLDER: &str = "Your home folder holds passwords, keys and settings, so a \
                                   workflow cannot use it as a whole. Pick a folder inside it, \
                                   such as Documents.";

/// Why a folder that has the home folder somewhere inside it cannot be used.
pub const HOLDS_THE_HOME_FOLDER: &str = "Your home folder is inside that one, so a workflow \
                                         cannot use it. Pick a folder inside your home folder, \
                                         such as Documents.";

/// Folders found directly in a home folder and nowhere else. A folder that
/// has one of them is taken for somebody's home folder, or a copy of one,
/// wherever it is.
pub const ONLY_IN_A_HOME_FOLDER: [(&str, Closed); 4] = [
    (".ssh", Closed::Keys),
    (".gnupg", Closed::Keys),
    (".password-store", Closed::Keys),
    (".mozilla", Closed::Browser),
];

/// The names on the way down to a closed folder, one below the other, and
/// what it holds. A last name that ends in `*` is the start of a name.
type Place = (&'static [&'static str], Closed);

/// Closed in a home folder on every system.
const EVERYWHERE: &[Place] = &[
    (&[".ssh"], Closed::Keys),
    (&[".gnupg"], Closed::Keys),
    (&[".password-store"], Closed::Keys),
    (&[".aws"], Closed::Keys),
    (&[".azure"], Closed::Keys),
    (&[".kube"], Closed::Keys),
    (&[".docker"], Closed::Keys),
    (&[".config", "gcloud"], Closed::Keys),
    (&[".config", "gh"], Closed::Keys),
];

const LINUX: &[Place] = &[
    (&[".local", "share", "keyrings"], Closed::Keys),
    (&[".local", "share", "kwalletd"], Closed::Keys),
    (&[".pki"], Closed::Keys),
    (&[".config", "1Password"], Closed::Keys),
    (&[".config", "Bitwarden"], Closed::Keys),
    (&[".thunderbird"], Closed::Keys),
    (&[".mozilla"], Closed::Browser),
    (&[".config", "google-chrome*"], Closed::Browser),
    (&[".config", "chromium"], Closed::Browser),
    (&[".config", "BraveSoftware"], Closed::Browser),
    (&[".config", "microsoft-edge*"], Closed::Browser),
    (&[".config", "vivaldi*"], Closed::Browser),
    (&[".config", "opera*"], Closed::Browser),
    (&["snap", "firefox"], Closed::Browser),
    (&["snap", "chromium"], Closed::Browser),
    (&["snap", "brave"], Closed::Browser),
    (&[".var", "app", "org.mozilla.firefox"], Closed::Browser),
    (&[".var", "app", "com.google.Chrome*"], Closed::Browser),
    (&[".var", "app", "org.chromium.Chromium"], Closed::Browser),
    (&[".var", "app", "com.brave.Browser"], Closed::Browser),
    (&[".var", "app", "com.microsoft.Edge*"], Closed::Browser),
    (&[".config", "autostart"], Closed::StartsByItself),
    (&[".config", "autostart-scripts"], Closed::StartsByItself),
    (&[".config", "plasma-workspace"], Closed::StartsByItself),
    (&[".config", "environment.d"], Closed::StartsByItself),
    (&[".config", "systemd"], Closed::StartsByItself),
    (&[".local", "share", "systemd"], Closed::StartsByItself),
];

const MACOS: &[Place] = &[
    (&["Library", "Keychains"], Closed::Keys),
    (
        &["Library", "Application Support", "1Password"],
        Closed::Keys,
    ),
    (
        &["Library", "Application Support", "Bitwarden"],
        Closed::Keys,
    ),
    (&["Library", "Thunderbird"], Closed::Keys),
    (&["Library", "Safari"], Closed::Browser),
    (&["Library", "Cookies"], Closed::Browser),
    (
        &["Library", "Containers", "com.apple.Safari*"],
        Closed::Browser,
    ),
    (
        &["Library", "Application Support", "Google", "Chrome*"],
        Closed::Browser,
    ),
    (
        &["Library", "Application Support", "Chromium"],
        Closed::Browser,
    ),
    (
        &["Library", "Application Support", "Firefox"],
        Closed::Browser,
    ),
    (
        &["Library", "Application Support", "BraveSoftware"],
        Closed::Browser,
    ),
    (
        &["Library", "Application Support", "Microsoft Edge*"],
        Closed::Browser,
    ),
    (
        &["Library", "Application Support", "Vivaldi"],
        Closed::Browser,
    ),
    (&["Library", "Application Support", "Arc"], Closed::Browser),
    (&["Library", "LaunchAgents"], Closed::StartsByItself),
    // These two are the whole computer's, and are found by name.
    (&["Library", "LaunchDaemons"], Closed::StartsByItself),
    (&["Library", "StartupItems"], Closed::StartsByItself),
];

const WINDOWS: &[Place] = &[
    (
        &["AppData", "Local", "Microsoft", "Credentials"],
        Closed::Keys,
    ),
    (
        &["AppData", "Roaming", "Microsoft", "Credentials"],
        Closed::Keys,
    ),
    (
        &["AppData", "Roaming", "Microsoft", "Protect"],
        Closed::Keys,
    ),
    (&["AppData", "Roaming", "Microsoft", "Crypto"], Closed::Keys),
    (&["AppData", "Local", "Microsoft", "Vault"], Closed::Keys),
    (&["AppData", "Roaming", "gcloud"], Closed::Keys),
    (&["AppData", "Roaming", "GitHub CLI"], Closed::Keys),
    (&["AppData", "Roaming", "Thunderbird"], Closed::Keys),
    (&["AppData", "Local", "Google", "Chrome*"], Closed::Browser),
    (&["AppData", "Local", "Chromium"], Closed::Browser),
    (&["AppData", "Local", "Microsoft", "Edge*"], Closed::Browser),
    (&["AppData", "Local", "BraveSoftware"], Closed::Browser),
    (&["AppData", "Local", "Vivaldi"], Closed::Browser),
    (&["AppData", "Roaming", "Mozilla"], Closed::Browser),
    (&["AppData", "Roaming", "Opera Software"], Closed::Browser),
    (
        &[
            "AppData",
            "Roaming",
            "Microsoft",
            "Windows",
            "Start Menu",
            "Programs",
            "Startup",
        ],
        Closed::StartsByItself,
    ),
];

/// Closed wherever it is: the start-up folder of everyone on a Windows
/// computer is not in any home folder.
const ANYWHERE: &[Place] = &[(
    &["Start Menu", "Programs", "Startup"],
    Closed::StartsByItself,
)];

/// What is kept in the folder at `location`, judged by the names on the way
/// to it. It knows the closed folders of another home folder, or of a copy of
/// one, as well as those of the person's own.
///
/// `location` is where the folder really is: a name says nothing about a
/// place that is reached through a link.
pub fn closed_by_name(location: &str) -> Option<Closed> {
    let names: Vec<&str> = location
        .split(['/', '\\'])
        .filter(|name| !name.is_empty())
        .collect();
    if names
        .iter()
        .any(|name| secret_name(&name.to_ascii_lowercase(), false))
    {
        return Some(Closed::Keys);
    }
    [EVERYWHERE, LINUX, MACOS, WINDOWS, ANYWHERE]
        .into_iter()
        .flatten()
        .find(|(place, _)| {
            names.windows(place.len()).any(|on_the_way| {
                on_the_way
                    .iter()
                    .zip(*place)
                    .all(|(name, wanted)| is_called(name, wanted))
            })
        })
        .map(|(_, closed)| *closed)
}

/// Whether `name` is `wanted`, or starts with it when `wanted` ends in `*`.
/// Upper and lower case count as the same: on many computers they are.
fn is_called(name: &str, wanted: &str) -> bool {
    match wanted.strip_suffix('*') {
        Some(start) => name
            .get(..start.len())
            .is_some_and(|begins| begins.eq_ignore_ascii_case(start)),
        None => name.eq_ignore_ascii_case(wanted),
    }
}

/// The closed folders of a home folder on `os`, each by its location below
/// that home folder, and what it holds.
pub fn closed_in_a_home_folder(os: HostOs) -> impl Iterator<Item = (PathBuf, Closed)> {
    let of_this_system = match os {
        HostOs::Linux | HostOs::OtherUnix => LINUX,
        HostOs::MacOs => MACOS,
        HostOs::Windows => WINDOWS,
    };
    EVERYWHERE
        .iter()
        .chain(of_this_system)
        .map(|(place, closed)| {
            let below = place
                .iter()
                .map(|name| name.trim_end_matches('*'))
                .collect();
            (below, *closed)
        })
}

/// The folders `os` keeps its own settings in, by their full locations.
/// Nobody's ordinary files are in them.
pub const fn closed_on_the_whole_computer(os: HostOs) -> &'static [&'static str] {
    match os {
        // What a program was started with, keys included, is under `/proc`.
        HostOs::Linux | HostOs::OtherUnix => &["/etc", "/proc", "/sys", "/dev", "/boot"],
        HostOs::MacOs => &["/private/etc", "/dev", "/System"],
        HostOs::Windows => &[r"C:\Windows"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY_KIND: [Closed; 5] = [
        Closed::SovrasOwn,
        Closed::Keys,
        Closed::Browser,
        Closed::StartsByItself,
        Closed::System,
    ];
    const EVERY_SYSTEM: [HostOs; 4] = [
        HostOs::Linux,
        HostOs::MacOs,
        HostOs::Windows,
        HostOs::OtherUnix,
    ];

    #[test]
    fn folders_of_keys_sign_ins_and_programs_that_start_are_known_by_name() {
        for (location, closed) in [
            ("/home/sam/.ssh", Closed::Keys),
            ("/home/sam/.ssh/old/deep", Closed::Keys),
            ("/home/sam/.aws", Closed::Keys),
            ("/home/sam/.config/gh", Closed::Keys),
            ("/home/sam/.local/share/keyrings", Closed::Keys),
            ("/Users/sam/Library/Keychains", Closed::Keys),
            (r"C:\Users\sam\.ssh", Closed::Keys),
            (
                r"C:\Users\sam\AppData\Roaming\Microsoft\Protect",
                Closed::Keys,
            ),
            ("/home/sam/.mozilla/firefox/abc.default", Closed::Browser),
            ("/home/sam/.config/google-chrome", Closed::Browser),
            (
                "/home/sam/.config/google-chrome-beta/Default",
                Closed::Browser,
            ),
            (
                "/Users/sam/Library/Application Support/Google/Chrome/Default",
                Closed::Browser,
            ),
            (
                r"C:\Users\sam\AppData\Local\Google\Chrome\User Data",
                Closed::Browser,
            ),
            ("/home/sam/.config/autostart", Closed::StartsByItself),
            ("/home/sam/.config/systemd/user", Closed::StartsByItself),
            ("/Users/sam/Library/LaunchAgents", Closed::StartsByItself),
            ("/Library/LaunchDaemons", Closed::StartsByItself),
            (
                r"C:\Users\sam\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup",
                Closed::StartsByItself,
            ),
            (
                r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Startup",
                Closed::StartsByItself,
            ),
            // Somebody else's, a copy of one, and another spelling.
            ("/media/disk/backup/home/ana/.ssh", Closed::Keys),
            ("/users/SAM/LIBRARY/launchagents", Closed::StartsByItself),
        ] {
            assert_eq!(closed_by_name(location), Some(closed), "{location}");
        }
    }

    #[test]
    fn ordinary_folders_are_open() {
        for location in [
            "/",
            "/home/sam",
            "/home/sam/Documents",
            "/home/sam/Documents/Invoices 2026",
            "/home/sam/Downloads/.hidden",
            "/home/sam/.config/some-program",
            "/home/sam/Library/Poems",
            "/Users/sam/Library/Mobile Documents/com~apple~CloudDocs/Invoices",
            "/Users/sam/Library/Application Support/Some Program",
            "/mnt/photos/Chrome cars",
            "/home/sam/Work/autostart",
            "/home/sam/Work/systemd notes",
            "/run/media/sam/disk/Scans",
            "/var/home/sam/Documents",
            r"C:\Users\sam\Documents",
            r"C:\Users\sam\OneDrive\Startup ideas",
            r"C:\Users\sam\AppData\Local\Some Program",
        ] {
            assert_eq!(closed_by_name(location), None, "{location}");
        }
    }

    #[test]
    fn the_closed_folders_of_a_home_folder_are_known_by_name_as_the_same_thing() {
        for os in EVERY_SYSTEM {
            let mut some = false;
            for (below, closed) in closed_in_a_home_folder(os) {
                some = true;
                let location = format!("/home/sam/{}", below.display());
                assert!(!location.contains('*'), "{location}");
                assert_eq!(closed_by_name(&location), Some(closed), "{location}");
            }
            assert!(some, "{os:?} has closed folders");
            assert_ne!(closed_on_the_whole_computer(os), [""; 0]);
        }
        for (name, closed) in ONLY_IN_A_HOME_FOLDER {
            assert_eq!(closed_by_name(name), Some(closed), "{name}");
        }
    }

    #[test]
    fn every_reason_says_what_is_kept_there_and_a_way_on_when_there_is_one() {
        for closed in EVERY_KIND {
            let here = closed.words();
            assert!(
                here.ends_with("so a workflow cannot use that folder."),
                "{here}"
            );
            let holds = closed.words_for_what_holds_it();
            assert!(holds.contains("inside that one"), "{holds}");
            assert!(
                holds.ends_with("so a workflow cannot use it. Pick a different folder inside it."),
                "{holds}"
            );
        }
        for home in [THE_HOME_FOLDER, HOLDS_THE_HOME_FOLDER] {
            assert!(home.ends_with("such as Documents."), "{home}");
            assert!(!home.contains("  "), "{home}");
        }
    }
}
