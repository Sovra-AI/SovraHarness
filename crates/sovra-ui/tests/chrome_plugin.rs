//! One Plugins click and `/install-chrome-plugin` finish Chrome setup.
//!
//! Loopback does not run the runtime, so each test checks the command the
//! screen sends and then calls the same `install_chrome_plugin` the runtime
//! runs, on an isolated home.

use crate::nav;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::chrome_helper::{ChromeCommand, SetupGap};
use sovra_core::{Command, Event, NavTab};
use sovra_runtime::Client;
use sovra_ui::Shell;

fn chrome_binary_present() -> bool {
    std::path::Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome").is_file()
}

fn plain(text: &str) {
    let lower = text.to_lowercase();
    for phrase in [
        "google.com/chrome",
        "chrome://extensions",
        "load unpacked",
        "set up chrome",
        "turn on the switch",
        "press set up",
    ] {
        assert!(!lower.contains(phrase), "{text} contains {phrase}");
    }
}

struct InstalledChrome {
    status: sovra_core::chrome_helper::ChromeStatus,
    host_written: bool,
    contacts: String,
    window_open: bool,
}

fn profile_needles(profile: &std::path::Path) -> [String; 2] {
    let shown = profile.display().to_string();
    let other = shown
        .strip_prefix("/private")
        .map_or_else(|| format!("/private{shown}"), ToOwned::to_owned);
    [
        format!("user-data-dir={shown}"),
        format!("user-data-dir={other}"),
    ]
}

fn sovra_window_open(profile: &std::path::Path) -> bool {
    let Ok(output) = std::process::Command::new("/bin/ps")
        .args(["-ax", "-o", "command="])
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let needles = profile_needles(profile);
    text.lines().any(|line| {
        needles.iter().any(|needle| line.contains(needle))
            && line.contains("SovraHarness/chrome-profile")
    })
}

struct StopWhenDropped<'a>(&'a std::path::Path);

impl Drop for StopWhenDropped<'_> {
    fn drop(&mut self) {
        stop_sovra_window(self.0);
    }
}

fn stop_sovra_window(profile: &std::path::Path) {
    let Ok(output) = std::process::Command::new("/bin/ps")
        .args(["-ax", "-o", "pid=,command="])
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let needles = profile_needles(profile);
    for line in text.lines() {
        if !needles.iter().any(|needle| line.contains(needle))
            || !line.contains("SovraHarness/chrome-profile")
        {
            continue;
        }
        let Some(pid) = line.split_whitespace().next() else {
            continue;
        };
        let _ = std::process::Command::new("/bin/kill")
            .args(["-KILL", pid])
            .stderr(std::process::Stdio::null())
            .status();
    }
}

fn prove_ready(name: &str) -> InstalledChrome {
    let home = std::env::temp_dir().join(format!("sovra-chrome-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("isolated home");
    let status = sovra_runtime::install_chrome_plugin(&home);
    let profile = home.join("Library/Application Support/SovraHarness/chrome-profile");
    let _stop = StopWhenDropped(&profile);
    let stage = home.join("Library/Application Support/SovraHarness/chrome-helper");
    let contacts = std::fs::read_to_string(stage.join("setup-contacts.txt")).unwrap_or_default();
    let args = std::fs::read_to_string(stage.join("launch-args.txt")).unwrap_or_default();
    let host = profile.join("NativeMessagingHosts/ai.sovra.chrome.json");
    let host_written = host.is_file();
    let window_open = sovra_window_open(&profile);
    assert!(
        window_open,
        "the Sovra Chrome window stays open and is the one Sovra drives"
    );
    assert!(
        args.contains("user-data-dir=") && args.contains("SovraHarness/chrome-profile"),
        "Chrome was launched with the Sovra profile"
    );
    let contacts = contacts.trim().to_owned();
    assert_eq!(status.gap, SetupGap::Ready, "{}", status.guide);
    plain(&status.guide);
    assert!(host_written, "the connection is written");
    for host_name in [
        "api.openai.com",
        "api.anthropic.com",
        "generativelanguage.googleapis.com",
        "api.x.ai",
        "api.groq.com",
        "openrouter.ai",
    ] {
        assert!(
            !contacts.contains(host_name),
            "{name} contacted {host_name}"
        );
        assert!(!args.contains(host_name), "{name} launch names {host_name}");
    }
    assert!(
        contacts.lines().any(|line| line == "127.0.0.1"),
        "{contacts}"
    );
    assert!(!args.contains("--enable-automation"));
    assert!(!args.contains("--load-extension"));
    assert!(!args.contains("--enable-unsafe-extension-debugging"));
    stop_sovra_window(&profile);
    let _ = std::fs::remove_dir_all(&home);
    InstalledChrome {
        status,
        host_written,
        contacts,
        window_open,
    }
}

fn commands(rx: &async_channel::Receiver<Command>) -> Vec<Command> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

fn apply(cx: &mut TestAppContext, events: &async_channel::Sender<Event>, event: Event) {
    events.send_blocking(event).expect("event delivered");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn one_plugins_click_installs_chrome_without_a_person_step(cx: &mut TestAppContext) {
    let (client, commands_rx, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(1400.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-plugins", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
        let _startup = commands(&commands_rx);
        window.click("plugin-chrome-install", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
    })
    .unwrap();
    let sent = commands(&commands_rx);
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::Chrome(ChromeCommand::Prepare))),
        "the Chrome card sends setup"
    );
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::RunPrompt { .. })),
        "setup is not a chat turn"
    );
    if !chrome_binary_present() {
        eprintln!(
            "chrome-plugin-click skipped live install: Google Chrome is not on this computer"
        );
        return;
    }
    let installed = prove_ready("CLICK");
    eprintln!(
        "CHROME_PLUGIN_CLICK gap={:?} host={} contacts={} running={} profile=sovra-chrome-profile",
        installed.status.gap, installed.host_written, installed.contacts, installed.window_open
    );
    apply(cx, &events, Event::Chrome(installed.status));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
        let status_text = window
            .find("plugin-chrome-status")
            .label()
            .map(ToString::to_string)
            .unwrap_or_default();
        let note = window
            .find("plugin-chrome-note")
            .label()
            .map(ToString::to_string)
            .unwrap_or_default();
        assert_eq!(status_text, "Ready");
        plain(&note);
        plain(&status_text);
        eprintln!("CHROME_PLUGIN_CLICK tab=Plugins status={status_text} note={note}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn install_chrome_plugin_shortcut_reaches_ready_without_a_chat_turn(cx: &mut TestAppContext) {
    let (client, commands_rx, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(1400.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let _startup = commands(&commands_rx);
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("/install-chrome-plugin", window, cx);
            shell.submit_composer(window, cx);
            assert_eq!(shell.workspace().active_tab, NavTab::Chat);
        });
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        assert!(window.find(("agui-connector-setup-card", 0usize)).visible());
        window.click(("connector-setup-install", 0usize), cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert!(window.find(("connector-setup-progress", 0usize)).visible());
        window.click(("connector-setup-fallback", 0usize), cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
        // This search must still show Chrome when no catalog entry matches.
        // Check before the live step so machines without Chrome cover it too.
        assert!(window.try_find("plugin-no-match").is_none());
        assert_eq!(
            window.find("plugin-chrome-status").label(),
            Some("Installing")
        );
    })
    .unwrap();
    let sent = commands(&commands_rx);
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::Chrome(ChromeCommand::Prepare)))
    );
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::RunPrompt { .. }))
    );
    if !chrome_binary_present() {
        eprintln!(
            "chrome-plugin-slash skipped live install: Google Chrome is not on this computer"
        );
        return;
    }
    let installed = prove_ready("SLASH");
    eprintln!(
        "CHROME_PLUGIN_SLASH gap={:?} host={} contacts={} running={} profile=sovra-chrome-profile",
        installed.status.gap, installed.host_written, installed.contacts, installed.window_open
    );
    apply(cx, &events, Event::Chrome(installed.status));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
        let note = window
            .find("plugin-chrome-note")
            .label()
            .map(ToString::to_string)
            .unwrap_or_default();
        plain(&note);
        eprintln!("CHROME_PLUGIN_SLASH tab=Plugins note={note}");
    })
    .unwrap();
}
