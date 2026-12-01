//! Boards a Code session can build for and deploy to. The list is deliberately
//! short and generic: the helper identifies the exact model on the device and
//! looks up its pinout and toolchain on the web, so a new board needs no code.

use serde::{Deserialize, Serialize};

/// How code reaches the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceKind {
    /// A Linux computer reached over SSH (a Raspberry Pi, a `BeagleBone`, a Jetson, …).
    Linux,
    /// A `MicroPython` board on USB (Pico, ESP32, …), driven with `mpremote`.
    MicroPython,
    /// An Arduino-compatible board on USB, driven with `arduino-cli`.
    Arduino,
}

/// One board family the device picker offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceModel {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: DeviceKind,
    /// What to type as the address, shown as the field's placeholder.
    pub address_hint: &'static str,
    /// The [`crate::raspberry_pi::Board`] whose pin map stands for this model, when the
    /// family shares one (every 40-pin Pi, every Pico).
    pub board_id: Option<&'static str>,
}

/// Every board the picker lists, most common first.
pub const DEVICE_MODELS: &[DeviceModel] = &[
    DeviceModel {
        id: "raspberry-pi",
        name: "Raspberry Pi",
        kind: DeviceKind::Linux,
        address_hint: "pi@raspberrypi.local",
        board_id: Some("pi-5"),
    },
    DeviceModel {
        id: "raspberry-pi-pico",
        name: "Raspberry Pi Pico",
        kind: DeviceKind::MicroPython,
        address_hint: "USB (found automatically)",
        board_id: Some("pico-2"),
    },
    DeviceModel {
        id: "beaglebone-black",
        name: "BeagleBone Black",
        kind: DeviceKind::Linux,
        address_hint: "debian@beaglebone.local",
        board_id: None,
    },
    DeviceModel {
        id: "beagleboard",
        name: "Other BeagleBoard (AI-64, BeaglePlay, BeagleY-AI)",
        kind: DeviceKind::Linux,
        address_hint: "debian@beagleplay.local",
        board_id: None,
    },
    DeviceModel {
        id: "jetson",
        name: "NVIDIA Jetson",
        kind: DeviceKind::Linux,
        address_hint: "user@jetson.local",
        board_id: None,
    },
    DeviceModel {
        id: "orange-pi",
        name: "Orange Pi, Radxa or Rock Pi",
        kind: DeviceKind::Linux,
        address_hint: "user@orangepi.local",
        board_id: None,
    },
    DeviceModel {
        id: "esp32",
        name: "ESP32 or ESP8266 (MicroPython)",
        kind: DeviceKind::MicroPython,
        address_hint: "USB (found automatically)",
        board_id: None,
    },
    DeviceModel {
        id: "arduino",
        name: "Arduino",
        kind: DeviceKind::Arduino,
        address_hint: "USB (found automatically)",
        board_id: None,
    },
    DeviceModel {
        id: "linux",
        name: "Another Linux computer",
        kind: DeviceKind::Linux,
        address_hint: "user@hostname.local",
        board_id: None,
    },
];

/// Longest address kept: `user@host`, an IP or a serial port path.
pub const MAX_ADDRESS_CHARS: usize = 200;

/// The board a session builds for and deploys to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceTarget {
    /// A [`DeviceModel::id`].
    pub model: String,
    /// `user@host` for Linux boards; a serial port or empty (auto) for USB boards.
    #[serde(default)]
    pub address: String,
    /// The exact model, a [`crate::raspberry_pi::Board`] id, when the person chose one
    /// ("Not sure" leaves it empty and the family's pin reference is used).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
}

/// The exact models a board choice can be narrowed to: every Raspberry Pi computer for
/// `raspberry-pi`, every Pico for `raspberry-pi-pico`, none for other boards.
pub fn exact_models(model_id: &str) -> Vec<&'static crate::raspberry_pi::Board> {
    let pico = match model_id {
        "raspberry-pi" => false,
        "raspberry-pi-pico" => true,
        _ => return Vec::new(),
    };
    crate::raspberry_pi::BOARDS
        .iter()
        .filter(|board| (board.family == crate::raspberry_pi::Family::Pico) == pico)
        .collect()
}

impl DeviceTarget {
    pub fn model(&self) -> Option<&'static DeviceModel> {
        device_model(&self.model)
    }

    /// The board's everyday name: the exact model when one was chosen.
    pub fn name(&self) -> &str {
        if let Some(board) = self.exact() {
            return board.name;
        }
        self.model().map_or(self.model.as_str(), |model| model.name)
    }

    /// The exact model chosen, when it belongs to this target's board family.
    pub fn exact(&self) -> Option<&'static crate::raspberry_pi::Board> {
        let id = self.board.as_deref()?;
        exact_models(&self.model)
            .into_iter()
            .find(|board| board.id == id)
    }

    /// Checks a target from the UI or a saved session.
    pub fn validate(&self) -> Result<(), String> {
        let model = self
            .model()
            .ok_or("Choose a board from the list.".to_owned())?;
        let address = self.address.trim();
        if address.chars().count() > MAX_ADDRESS_CHARS
            || address
                .chars()
                .any(|ch| ch.is_control() || ch == '\'' || ch == '"' || ch == '`')
        {
            return Err("Use a plain address such as pi@raspberrypi.local.".into());
        }
        if self.board.is_some() && self.exact().is_none() {
            return Err(format!("Choose a {} model from the list.", model.name));
        }
        if model.kind == DeviceKind::Linux && address.is_empty() {
            return Err(format!(
                "Add the address of your {}, such as {}.",
                model.name, model.address_hint
            ));
        }
        Ok(())
    }

    /// Tells the helper which board this project runs on, for every turn.
    /// The board whose pin map this target can show, when its family has one.
    pub fn board(&self) -> Option<&'static crate::raspberry_pi::Board> {
        self.model()
            .and_then(|model| model.board_id)
            .and_then(crate::raspberry_pi::board)
            .filter(|board| !board.pin_maps().is_empty())
    }

    /// [`Self::context`] plus the board's pin reference, for the helper's instructions.
    /// An exact model gets its own reference, even one without a header (a Compute
    /// Module's warning about its carrier board matters more than a wrong map).
    pub fn prompt_context(&self) -> String {
        let mut text = self.context();
        if let Some(board) = self.exact() {
            text.push_str("\n\nPin reference for this exact model:\n");
            text.push_str(&board.gpio_guide());
        } else if let Some(board) = self.board() {
            text.push_str(
                "\n\nPin reference for this board family (check the exact model on the board):\n",
            );
            text.push_str(&board.gpio_guide());
        }
        text
    }

    pub fn context(&self) -> String {
        let address = self.address.trim();
        let reach = match self.model().map(|model| model.kind) {
            Some(DeviceKind::Linux) => format!(
                "It is a Linux computer reached with `ssh {address}` (keys, BatchMode; never prompt for a password)."
            ),
            Some(DeviceKind::MicroPython) => format!(
                "It runs MicroPython on USB{}; use `mpremote`.",
                port_note(address)
            ),
            Some(DeviceKind::Arduino) => format!(
                "It is programmed over USB{} with `arduino-cli`.",
                port_note(address)
            ),
            None => String::new(),
        };
        format!(
            "This project runs on a {}. {reach} Before using pins or hardware, confirm the exact \
             model and look up its pinout and libraries on the web.",
            self.name()
        )
    }

    /// The request the **Deploy** button sends: copy, start, and show it working.
    pub fn deploy_request(&self, project_name: &str) -> String {
        let address = self.address.trim();
        let folder = remote_folder(project_name);
        match self.model().map(|model| model.kind) {
            Some(DeviceKind::Linux) => format!(
                "Deploy this project to my {name} at {address} and start it.\n\
                 1. Check the board answers: `ssh -o BatchMode=yes -o ConnectTimeout=10 {address} 'cat /proc/device-tree/model 2>/dev/null; uname -m'`.\n\
                 2. Build anything that must be built on this computer first (cross-compile for the board's architecture if needed).\n\
                 3. Copy the project with `rsync -az --delete --exclude .git --exclude target --exclude node_modules --exclude .venv ./ {address}:{folder}/` (create the folder first with ssh).\n\
                 4. Install what it needs on the board, then start it there (keep a long-running program running with nohup or a systemd user service) and show me its first output.\n\
                 5. Tell me in one line how to see it running.",
                name = self.name(),
            ),
            Some(DeviceKind::MicroPython) => format!(
                "Deploy this project to my {name} over USB{port} and start it.\n\
                 1. Find the board with `mpremote connect list` (install mpremote with pip if it's missing).\n\
                 2. Copy the project's MicroPython files with `mpremote {connect}cp` (main.py and its modules; `fs cp -r` for folders).\n\
                 3. Reset the board with `mpremote {connect}reset`, then show me its first output with a short, bounded `mpremote {connect}run` or a timed read.\n\
                 4. Tell me in one line what it is doing now.",
                name = self.name(),
                port = port_note(address),
                connect = connect_arg(address),
            ),
            Some(DeviceKind::Arduino) => format!(
                "Deploy this sketch to my {name} over USB{port}.\n\
                 1. Find the board and its FQBN with `arduino-cli board list` (install the core it needs if missing).\n\
                 2. Compile with `arduino-cli compile --fqbn <fqbn> .` and upload with `arduino-cli upload -p <port> --fqbn <fqbn> .`.\n\
                 3. Show me its first serial output with a short, bounded `arduino-cli monitor` read.\n\
                 4. Tell me in one line what it is doing now.",
                name = self.name(),
                port = port_note(address),
            ),
            None => format!("Deploy this project to my {} and start it.", self.name()),
        }
    }
}

pub fn device_model(id: &str) -> Option<&'static DeviceModel> {
    DEVICE_MODELS.iter().find(|model| model.id == id)
}

fn port_note(address: &str) -> String {
    if address.is_empty() {
        String::new()
    } else {
        format!(" at {address}")
    }
}

fn connect_arg(address: &str) -> String {
    if address.is_empty() {
        String::new()
    } else {
        format!("connect {address} ")
    }
}

/// Where a Linux board keeps the project: one folder per project under `~/sovra`.
fn remote_folder(project_name: &str) -> String {
    let name: String = project_name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches('-');
    format!("~/sovra/{}", if name.is_empty() { "project" } else { name })
}

#[cfg(test)]
mod tests {
    use super::{DEVICE_MODELS, DeviceKind, DeviceTarget, device_model};

    fn target(model: &str, address: &str) -> DeviceTarget {
        DeviceTarget {
            board: None,
            model: model.into(),
            address: address.into(),
        }
    }

    #[test]
    fn the_picker_lists_pi_beaglebone_and_microcontrollers() {
        for id in [
            "raspberry-pi",
            "beaglebone-black",
            "raspberry-pi-pico",
            "esp32",
            "arduino",
        ] {
            assert!(device_model(id).is_some(), "{id}");
        }
        let mut ids: Vec<_> = DEVICE_MODELS.iter().map(|m| m.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), DEVICE_MODELS.len());
    }

    #[test]
    fn linux_boards_need_an_address_and_usb_boards_do_not() {
        assert!(target("raspberry-pi", "").validate().is_err());
        assert!(
            target("raspberry-pi", "pi@raspberrypi.local")
                .validate()
                .is_ok()
        );
        assert!(target("raspberry-pi-pico", "").validate().is_ok());
        assert!(target("nope", "").validate().is_err());
    }

    #[test]
    fn addresses_cannot_break_out_of_a_command() {
        assert!(
            target("raspberry-pi", "pi@host'; rm -rf ~")
                .validate()
                .is_err()
        );
        assert!(target("raspberry-pi", "pi@host\nboom").validate().is_err());
    }

    #[test]
    fn deploy_requests_name_the_board_and_the_way_to_reach_it() {
        let pi = target("raspberry-pi", "pi@raspberrypi.local").deploy_request("Garden Lights!");
        assert!(pi.contains("Raspberry Pi at pi@raspberrypi.local"));
        assert!(pi.contains("pi@raspberrypi.local:~/sovra/garden-lights/"));
        let pico = target("raspberry-pi-pico", "").deploy_request("x");
        assert!(pico.contains("mpremote cp"));
        let uno = target("arduino", "/dev/ttyACM0").deploy_request("x");
        assert!(uno.contains("arduino-cli upload"));
        assert!(uno.contains("/dev/ttyACM0"));
        assert_eq!(
            target("beaglebone-black", "debian@bb.local")
                .model()
                .map(|m| m.kind),
            Some(DeviceKind::Linux)
        );
    }

    #[test]
    fn every_turn_knows_the_board() {
        let context = target("beaglebone-black", "debian@beaglebone.local").context();
        assert!(context.contains("BeagleBone Black"));
        assert!(context.contains("ssh debian@beaglebone.local"));
        assert!(context.contains("on the web"));
    }

    #[test]
    fn pi_and_pico_targets_show_a_pin_map_and_tell_the_helper_about_it() {
        let pi = target("raspberry-pi", "pi@raspberrypi.local");
        assert_eq!(pi.board().map(|board| board.id), Some("pi-5"));
        assert!(pi.prompt_context().contains("40-pin GPIO connector"));
        let pico = target("raspberry-pi-pico", "");
        assert_eq!(pico.board().map(|board| board.id), Some("pico-2"));
        assert!(pico.prompt_context().contains("Pico edge pins"));
        let uno = target("arduino", "/dev/ttyACM0");
        assert!(uno.board().is_none());
        assert_eq!(uno.prompt_context(), uno.context());
    }

    #[test]
    fn an_exact_model_gets_its_own_name_and_pins() {
        let computers = super::exact_models("raspberry-pi");
        let picos = super::exact_models("raspberry-pi-pico");
        assert_eq!(
            computers.len() + picos.len(),
            crate::raspberry_pi::BOARDS.len()
        );
        assert_eq!(
            super::exact_models("arduino"),
            Vec::<&crate::raspberry_pi::Board>::new()
        );

        let mut old = target("raspberry-pi", "pi@raspberrypi.local");
        old.board = Some("pi-1-a".into());
        assert_eq!(old.validate(), Ok(()));
        assert!(old.context().contains("Raspberry Pi 1 Model A"));
        assert!(old.prompt_context().contains("26-pin"));

        let mut module = target("raspberry-pi", "pi@cm.local");
        module.board = Some("cm-4".into());
        assert!(module.prompt_context().contains("carrier"));

        let mut wireless = target("raspberry-pi-pico", "");
        wireless.board = Some("pico-w".into());
        assert!(wireless.prompt_context().contains("Pin('LED')"));

        // A Pico can't be chosen for a Pi computer, nor an unknown model.
        let mut wrong = target("raspberry-pi", "pi@raspberrypi.local");
        wrong.board = Some("pico-w".into());
        assert!(wrong.validate().is_err());
        wrong.board = Some("pi-9".into());
        assert!(wrong.validate().is_err());
    }
}
