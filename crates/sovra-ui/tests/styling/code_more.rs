//! More's layout: the everyday settings as even rows with no blank space between
//! them, a real How much it asks picker, Saving your work in plain words, Advanced
//! closed until opened, and Archive last. At the smallest window, a wide one and at
//! 200% text, in both themes.

use super::*;
use sovra_core::code::GitStatus;
use sovra_core::code::more::{self, MoreSection};

const AT: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
const PANE: &str = "code-strip-scroll";
/// The everyday rows, top to bottom.
const ROWS: [&str; 4] = [
    "code-helper-field",
    "code-model-field",
    "code-thinking-field",
    "code-mode-field",
];

fn changed_files() -> GitStatus {
    let mut output = format!("# branch.oid {}\0# branch.head main\0", "a".repeat(40));
    for name in ["index.html", "style.css", "app.js"] {
        output.push_str("? ");
        output.push_str(name);
        output.push('\0');
    }
    GitStatus::parse(&output)
}

#[gpui_kit::test]
fn more_shows_even_rows_and_keeps_advanced_closed_until_opened(cx: &mut TestAppContext) {
    for (width, height, scale) in AT {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let at = format!("{width}x{height} {scale}% {theme:?}");
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(theme, None, cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Code, cx);
                    shell
                });
                Root::new(shell, window, cx)
            });
            assert_eq!(take(&commands), CodeCommand::Load);
            let s = session("more");
            deliver(
                &events,
                CodeEvent::Loaded {
                    sessions: vec![s.clone()],
                    sandboxed: false,
                },
                cx,
            );
            deliver(&events, CodeEvent::Opened(s.clone()), cx);
            deliver(
                &events,
                CodeEvent::Git {
                    session_id: s.id.clone(),
                    status: Some(changed_files()),
                },
                cx,
            );
            let _ = std::iter::from_fn(|| commands.try_recv().ok()).count();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                open_more(window, cx);
                let scaled = |value: f32| px(value * f32::from(scale) / 100.);
                // Each row follows the one above it by about one spacing step:
                // nothing is held open for a line that is not there. Both rows are
                // measured in the same frame, as scrolling moves them together.
                // With no model set up yet, Set up a model sits under Model.
                let mut rows = ROWS.to_vec();
                if window.try_find("code-manage-models").is_some() {
                    rows.insert(2, "code-manage-models");
                }
                for (row, next) in rows.iter().zip(rows.iter().skip(1)) {
                    reveal(window, PANE, *row, cx);
                    let bounds = window.find(*row).bounds();
                    assert!(
                        bounds.size.height < scaled(36.) * 3.,
                        "{at}: {row} is {:?} tall",
                        bounds.size.height
                    );
                    let gap = window.find(*next).bounds().top() - bounds.bottom();
                    assert!(
                        gap >= px(0.) && gap <= scaled(24.),
                        "{at}: {gap:?} of blank space between {row} and {next}"
                    );
                }
                // The four everyday settings say what they are set to.
                for (id, label) in [
                    ("code-helper", "Who does the coding: Sovra"),
                    ("code-model", "Code session model: Same as chat"),
                    (
                        "code-thinking-level",
                        "How much the helper thinks: Think a little",
                    ),
                    ("code-more-mode", "How much it asks: Ask first"),
                ] {
                    reveal(window, PANE, id, cx);
                    assert_eq!(window.find(id).label(), Some(label), "{at}");
                }
                // The lone model button is gone without a phone to need it.
                assert!(window.try_find("code-model-change").is_none(), "{at}");
                // Saving your work in plain words.
                reveal(window, PANE, MoreSection::Saving.id(), cx);
                reveal(window, PANE, "code-git-files", cx);
                assert_eq!(
                    window.find("code-git-files").label(),
                    Some("3 files changed since the last save. Show which"),
                    "{at}"
                );
                reveal(window, PANE, "code-git-commit", cx);
                reveal(window, PANE, "code-git-try", cx);
                // Advanced starts closed: its contents are not there at all.
                for id in [
                    "code-more-advanced-part",
                    "code-agent",
                    "code-language",
                    "code-instructions",
                    "code-thinking",
                    "code-git-branch",
                    "code-git-worktree",
                    "code-git-refresh",
                ] {
                    assert!(window.try_find(id).is_none(), "{at}: {id} before Advanced");
                }
                // Terminal and Review are under More only where the top bar has no
                // room for them.
                assert_eq!(
                    window.try_find("code-more-console").is_none(),
                    width > 700.,
                    "{at}"
                );
                open_advanced(window, PANE, cx);
                for id in [
                    "code-agent",
                    "code-language",
                    "code-instructions",
                    "code-thinking",
                    "code-copy-draft",
                    "code-git-branch",
                    "code-git-worktree",
                    "code-git-refresh",
                ] {
                    reveal(window, PANE, id, cx);
                }
                // Archive is last, apart, with what it does.
                reveal(window, PANE, "code-archive", cx);
                let archive = window.find(MoreSection::Archive.id()).bounds();
                let refresh = window.find("code-git-refresh").bounds();
                assert!(archive.top() >= refresh.bottom(), "{at}: Archive is last");
                assert_eq!(
                    window.find("code-archive").label(),
                    Some(more::ARCHIVE),
                    "{at}"
                );
                // And Advanced closes again.
                reveal(window, PANE, MoreSection::Advanced.id(), cx);
                window.click(MoreSection::Advanced.id(), cx);
                window.render_frame(cx);
                assert!(window.try_find("code-more-advanced-part").is_none(), "{at}");
            })
            .unwrap();
        }
    }
}

/// How much it asks is a picker with the same choices as the chip under the box,
/// and choosing one sends the same command.
#[gpui_kit::test]
fn how_much_it_asks_is_chosen_in_more(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    assert_eq!(take(&commands), CodeCommand::Load);
    let s = session("asks");
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![s.clone()],
            sandboxed: false,
        },
        cx,
    );
    deliver(&events, CodeEvent::Opened(s.clone()), cx);
    let _ = std::iter::from_fn(|| commands.try_recv().ok()).count();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        open_more(window, cx);
        reveal(window, PANE, "code-more-mode", cx);
        window.click("code-more-mode", cx);
        window.render_frame(cx);
        window.input("Plan only", cx);
        window.render_frame(cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx);
    assert_eq!(
        take(&commands),
        CodeCommand::SetMode {
            session_id: s.id,
            mode: PermissionMode::Plan,
        }
    );
}
