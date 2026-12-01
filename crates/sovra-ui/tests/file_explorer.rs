//! The File explorer is on the fresh window and lists a real folder.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::code::ProjectFiles as _;
use sovra_core::file_explorer::{ExplorerCommand, ExplorerEvent};
use sovra_core::{Command, Event};
use sovra_files::LocalProjectFiles;
use sovra_runtime::Client;
use sovra_ui::Shell;

#[gpui_kit::test]
fn chat_controls_leave_the_file_explorer(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("Remember my shopping list", window, cx);
        });
        window.render_frame(cx);
        window.click("file-explorer", cx);
        window.render_frame(cx);
        assert!(window.find("file-explorer-page").visible());
        window.click("chat-new-btn", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("file-explorer-page").is_none(),
            "New chat must reveal the conversation"
        );
        assert!(window.find("chat-composer-input").visible());
        assert_eq!(shell.read(cx).workspace().messages, Vec::new());

        window.click("file-explorer", cx);
        window.render_frame(cx);
        window.click(("chat-thread-row", 0usize), cx);
        window.render_frame(cx);
        assert!(
            window.try_find("file-explorer-page").is_none(),
            "Opening a saved conversation must reveal it"
        );
        assert!(window.find("chat-composer-input").visible());
        assert_eq!(
            shell.read(cx).workspace().messages[0].text,
            "Remember my shopping list"
        );
    })
    .expect("chat navigation");
}

#[gpui_kit::test]
fn file_explorer_skill_opens_the_explorer_without_a_coding_session(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    cx.run_until_parked();
    while commands.try_recv().is_ok() {}
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            // Skills stages a shortcut with a trailing separator; without it,
            // Enter first accepts the still-open completion menu.
            shell.fill_composer_draft("/file-explorer ", window, cx);
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
        assert!(window.find("file-explorer-page").visible());
        assert!(window.find("file-explorer-choose").visible());
    })
    .expect("skill opens explorer");
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| matches!(command, Command::Code(_)))
    );
}

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn take_command(
    commands: &async_channel::Receiver<Command>,
    mut matches: impl FnMut(&Command) -> bool,
) -> Command {
    for _ in 0..64 {
        let Ok(command) = commands.try_recv() else {
            break;
        };
        if matches(&command) {
            return command;
        }
    }
    panic!("the File explorer did not ask for the folder");
}

#[gpui_kit::test]
fn file_explorer_lists_and_opens_a_real_folder(cx: &mut TestAppContext) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "sovra-file-explorer-{}-{nanos}",
        std::process::id()
    )));
    let source = fixture.0.join("source");
    std::fs::create_dir_all(source.join("notes")).expect("notes");
    std::fs::create_dir(source.join("vacant")).expect("empty folder");
    std::fs::write(source.join("notes/hello.txt"), "hello from disk\n").expect("hello");
    std::fs::write(source.join("keep.txt"), "leave me\n").expect("keep");
    let outside = fixture.0.join("secret.txt");
    std::fs::write(&outside, "secret\n").expect("outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, source.join("notes/leap")).expect("link");

    let files = LocalProjectFiles::new(fixture.0.join("snapshots"));
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("file-explorer-page").is_none(),
            "the window opened on the explorer instead of leaving it behind its control"
        );
        let control = window.find("file-explorer");
        assert!(control.visible(), "File explorer is not on screen");
        assert_eq!(control.label(), Some("File explorer"));
        window.click("file-explorer", cx);
        window.render_frame(cx);
        assert!(window.find("file-explorer-page").visible());
    })
    .expect("open explorer");

    shell.update(cx, |shell, cx| shell.use_explorer_folder(&source, cx));
    let Command::FileExplorer(ExplorerCommand::List {
        request_id,
        root,
        relative,
    }) = take_command(&commands, |command| {
        matches!(command, Command::FileExplorer(ExplorerCommand::List { .. }))
    })
    else {
        panic!("list");
    };
    assert_eq!(relative, "");
    let listed = files.list(&root, &relative).expect("list the folder");
    events
        .send_blocking(Event::FileExplorer(ExplorerEvent::Listed {
            request_id,
            result: Ok(listed),
        }))
        .expect("listed");
    cx.run_until_parked();

    let mut labels = Vec::new();
    let mut notes = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("file-explorer-empty").is_none());
        let mut index = 0usize;
        while let Some(row) = window.try_find(("file-explorer-entry", index)) {
            let label = row.label().unwrap_or("").to_owned();
            if label == "Folder notes" {
                notes = Some(index);
            }
            labels.push(label);
            index += 1;
        }
        let notes = notes.expect("notes folder");
        window.click(("file-explorer-entry", notes), cx);
    })
    .expect("rows");
    labels.sort_unstable();
    assert_eq!(labels, ["File keep.txt", "Folder notes", "Folder vacant"]);
    assert!(labels.iter().all(|label| !label.contains("secret.txt")));

    let Command::FileExplorer(ExplorerCommand::List {
        request_id,
        root,
        relative,
    }) = take_command(&commands, |command| {
        matches!(command, Command::FileExplorer(ExplorerCommand::List { .. }))
    })
    else {
        panic!("open folder");
    };
    assert_eq!(relative, "notes");
    let listed = files.list(&root, &relative).expect("list notes");
    events
        .send_blocking(Event::FileExplorer(ExplorerEvent::Listed {
            request_id,
            result: Ok(listed),
        }))
        .expect("notes listed");
    cx.run_until_parked();

    let mut nested = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let mut hello = None;
        let mut index = 0usize;
        while let Some(row) = window.try_find(("file-explorer-entry", index)) {
            let label = row.label().unwrap_or("").to_owned();
            if label == "File hello.txt" {
                hello = Some(index);
            }
            assert_ne!(label, "File secret.txt");
            nested.push(label);
            index += 1;
        }
        window.click(("file-explorer-entry", hello.expect("hello")), cx);
    })
    .expect("open hello");
    nested.sort_unstable();
    assert!(nested.iter().any(|label| label == "File hello.txt"));
    assert!(nested.iter().all(|label| !label.contains("secret.txt")));

    let Command::FileExplorer(ExplorerCommand::Open {
        request_id,
        root,
        relative,
    }) = take_command(&commands, |command| {
        matches!(command, Command::FileExplorer(ExplorerCommand::Open { .. }))
    })
    else {
        panic!("open file");
    };
    assert_eq!(relative, "notes/hello.txt");
    let text = files.read_text(&root, &relative).expect("read hello");
    events
        .send_blocking(Event::FileExplorer(ExplorerEvent::Opened {
            request_id,
            result: Ok(text),
        }))
        .expect("opened");
    cx.run_until_parked();
    let shown = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window
                .find("file-explorer-text")
                .label()
                .unwrap_or("")
                .to_owned()
        })
        .expect("preview");
    assert_eq!(
        shown,
        std::fs::read_to_string(source.join("notes/hello.txt")).expect("hello bytes")
    );
    assert_eq!(
        std::fs::read_to_string(source.join("keep.txt")).expect("keep bytes"),
        "leave me\n"
    );
    assert_eq!(
        std::fs::read_to_string(&outside).expect("secret bytes"),
        "secret\n"
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click("file-explorer-up", cx);
    })
    .expect("up");
    let Command::FileExplorer(ExplorerCommand::List {
        request_id,
        root,
        relative,
    }) = take_command(&commands, |command| {
        matches!(command, Command::FileExplorer(ExplorerCommand::List { .. }))
    })
    else {
        panic!("back");
    };
    assert_eq!(relative, "");
    let listed = files.list(&root, &relative).expect("list again");
    events
        .send_blocking(Event::FileExplorer(ExplorerEvent::Listed {
            request_id,
            result: Ok(listed),
        }))
        .expect("root again");
    cx.run_until_parked();

    let mut vacant = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let mut index = 0usize;
        while let Some(row) = window.try_find(("file-explorer-entry", index)) {
            if row.label() == Some("Folder vacant") {
                vacant = Some(index);
            }
            index += 1;
        }
        window.click(("file-explorer-entry", vacant.expect("vacant")), cx);
    })
    .expect("vacant");
    let Command::FileExplorer(ExplorerCommand::List {
        request_id,
        root,
        relative,
    }) = take_command(&commands, |command| {
        matches!(command, Command::FileExplorer(ExplorerCommand::List { .. }))
    })
    else {
        panic!("empty folder");
    };
    assert_eq!(relative, "vacant");
    let listed = files.list(&root, &relative).expect("list vacant");
    assert_eq!(listed.items, []);
    events
        .send_blocking(Event::FileExplorer(ExplorerEvent::Listed {
            request_id,
            result: Ok(listed),
        }))
        .expect("vacant listed");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let empty = window
            .find("file-explorer-empty")
            .label()
            .unwrap_or("")
            .to_owned();
        assert_eq!(empty, "This folder is empty.");
        assert!(window.try_find(("file-explorer-entry", 0usize)).is_none());
    })
    .expect("empty");
    let outside_listed = labels
        .iter()
        .chain(nested.iter())
        .any(|label| label.contains("secret.txt"));
    assert!(!outside_listed);
}

#[gpui_kit::test]
fn file_explorer_opens_at_the_minimum_window(cx: &mut TestAppContext) {
    let (client, _, _) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let control = window.find("file-explorer");
        assert!(
            control.visible(),
            "File explorer is not reachable at 640×420"
        );
        assert_eq!(control.label(), Some("File explorer"));
        window.click("file-explorer", cx);
        window.render_frame(cx);
        assert!(window.find("file-explorer-page").visible());
    })
    .expect("minimum window");
}
