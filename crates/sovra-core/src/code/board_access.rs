//! Getting a board ready for the Code workspace: the official set-up steps, and
//! letting Sovra in with an SSH key so **Deploy** can copy and start projects
//! without a password, as `ssh-copy-id` does in the Raspberry Pi and `BeagleBoard`
//! guides. The runtime runs `ssh` and installs the key; this file holds the rules.

/// Where a board's sign-in stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardAccess {
    Checking,
    /// This computer has never met this board. Nothing is recorded and no
    /// password is sent until the person says it is theirs
    /// (`CodeCommand::TrustBoard`).
    ConfirmIdentity {
        /// The board's identity as `ssh` prints it (`SHA256:…`).
        fingerprint: String,
    },
    /// The board answered, but doesn't accept this computer's key yet.
    NeedsKey {
        /// This computer's public key, to show and to install.
        public_key: String,
    },
    Adding,
    /// `ssh` reaches the board with a key: Deploy will work.
    Ready,
    Failed(String),
}

/// One board's official getting-started guide, in plain steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardGuide {
    pub url: &'static str,
    pub steps: &'static [&'static str],
}

/// The official guide for a board in `code::DEVICE_MODELS`, when there is one.
pub fn guide(model_id: &str) -> Option<BoardGuide> {
    match model_id {
        "raspberry-pi" => Some(BoardGuide {
            url: "https://www.raspberrypi.com/documentation/computers/getting-started.html",
            steps: &[
                "Put Raspberry Pi OS on the card with Raspberry Pi Imager. In its settings, choose a username and password and turn on SSH.",
                "Start the Pi on the same network as this computer. It is usually reached as raspberrypi.local.",
                "Check your username and the Pi's address below. Sovra asks for your Pi password once, then signs in by itself.",
            ],
        }),
        "raspberry-pi-pico" => Some(BoardGuide {
            url: "https://www.raspberrypi.com/documentation/microcontrollers/micropython.html",
            steps: &[
                "Hold BOOTSEL, plug the Pico in by USB and copy the MicroPython file onto it, as the guide shows.",
                "Leave it plugged in. Sovra finds it on USB, so it needs no address or key.",
            ],
        }),
        "beaglebone-black" => Some(BoardGuide {
            url: "https://docs.beagleboard.org/boards/beaglebone/black/",
            steps: &[
                "Plug the board into this computer with its USB cable, or into your network. It starts Debian on its own.",
                "It is reached as debian@beaglebone.local, or debian@192.168.7.2 over the USB cable.",
                "Sovra asks for the board's password once (temppwd unless you changed it), then signs in by itself.",
            ],
        }),
        "beagleboard" => Some(BoardGuide {
            url: "https://docs.beagleboard.org/boards/",
            steps: &[
                "Start the board with its Debian image, plugged in by USB or on your network.",
                "Check its username and address below (for example debian@beagleplay.local). Sovra asks for its password once, then signs in by itself.",
            ],
        }),
        "esp32" => Some(BoardGuide {
            url: "https://docs.micropython.org/en/latest/esp32/tutorial/intro.html",
            steps: &[
                "Plug the board into this computer with a USB cable that carries data (some only charge).",
                "Sovra finds it on USB and can put MicroPython on it for you, so there is nothing else to set up.",
            ],
        }),
        "arduino" => Some(BoardGuide {
            url: "https://docs.arduino.cc/learn/starting-guide/getting-started-arduino/",
            steps: &[
                "Plug the Arduino into this computer with its USB cable.",
                "Sovra finds it on USB and installs the tools it needs, so there is nothing else to set up.",
            ],
        }),
        _ => None,
    }
}

/// `user@host` split for SSH. A Linux board needs both, so the key lands in the
/// right account.
pub fn split_address(address: &str) -> Result<(&str, &str), String> {
    let address = address.trim();
    let invalid =
        || "Write the board's address as user@address, like pi@raspberrypi.local.".to_owned();
    let (user, host) = address.split_once('@').ok_or_else(invalid)?;
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '%'))
    };
    if plain(user) && plain(host) && !user.contains(':') {
        Ok((user, host))
    } else {
        Err(invalid())
    }
}

/// Whether `line` is an OpenSSH public key we can safely quote into a shell command.
pub fn valid_public_key(line: &str) -> bool {
    let mut parts = line.trim().splitn(3, ' ');
    let (Some(kind), Some(body)) = (parts.next(), parts.next()) else {
        return false;
    };
    let comment = parts.next().unwrap_or_default();
    let known_kind = matches!(
        kind,
        "ssh-ed25519"
            | "ssh-rsa"
            | "ecdsa-sha2-nistp256"
            | "ecdsa-sha2-nistp384"
            | "ecdsa-sha2-nistp521"
    );
    known_kind
        && !body.is_empty()
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
        && comment
            .chars()
            .all(|c| !c.is_control() && c != '\'' && c != '\\')
}

/// The command run on the board to add `public_key` once, as `ssh-copy-id` does:
/// create `~/.ssh` and `authorized_keys` with private permissions and append the
/// key unless it is already there. `None` for a key that isn't safe to quote.
pub fn install_command(public_key: &str) -> Option<String> {
    let key = public_key.trim();
    valid_public_key(key).then(|| {
        format!(
            "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && chmod 700 ~/.ssh && \
             chmod 600 ~/.ssh/authorized_keys && (grep -qxF '{key}' ~/.ssh/authorized_keys || \
             printf '%s\\n' '{key}' >> ~/.ssh/authorized_keys)"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{guide, install_command, split_address, valid_public_key};

    const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGq8x2m+1/9z sovra@studio";

    #[test]
    fn official_guides_cover_the_pi_and_beaglebone() {
        let pi = guide("raspberry-pi").expect("pi");
        assert!(
            pi.url
                .starts_with("https://www.raspberrypi.com/documentation/")
        );
        assert!(pi.steps.iter().any(|step| step.contains("turn on SSH")));
        let beagle = guide("beaglebone-black").expect("beaglebone");
        assert!(beagle.url.starts_with("https://docs.beagleboard.org/"));
        assert!(
            beagle
                .steps
                .iter()
                .any(|step| step.contains("debian@beaglebone.local"))
        );
        assert!(beagle.steps.iter().any(|step| step.contains("temppwd")));
        for board in ["raspberry-pi-pico", "beagleboard", "esp32", "arduino"] {
            assert!(
                guide(board).is_some_and(|guide| !guide.steps.is_empty()),
                "{board} has first steps"
            );
        }
        assert!(guide("jetson").is_none());
    }

    #[test]
    fn addresses_need_a_user_and_a_plain_host() {
        assert_eq!(
            split_address(" pi@raspberrypi.local "),
            Ok(("pi", "raspberrypi.local"))
        );
        assert_eq!(
            split_address("debian@192.168.7.2"),
            Ok(("debian", "192.168.7.2"))
        );
        assert!(split_address("raspberrypi.local").is_err());
        assert!(split_address("pi@host; rm -rf /").is_err());
        assert!(split_address("@host").is_err());
    }

    #[test]
    fn only_plain_public_keys_are_installed() {
        assert!(valid_public_key(KEY));
        assert!(!valid_public_key("ssh-ed25519 AAAA' ; rm -rf ~ '"));
        assert!(!valid_public_key("ssh-dss AAAA"));
        assert!(!valid_public_key("-----BEGIN OPENSSH PRIVATE KEY-----"));
        let command = install_command(KEY).expect("command");
        assert!(
            command.contains(
                "grep -qxF 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGq8x2m+1/9z sovra@studio'"
            )
        );
        assert!(command.contains("chmod 600 ~/.ssh/authorized_keys"));
        assert_eq!(install_command("not a key"), None);
    }
}
