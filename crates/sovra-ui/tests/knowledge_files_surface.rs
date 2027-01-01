//! Folders on the Knowledge page shows the names and text of a real folder.
//!
//! The catalogue and the opened passage come from `LocalFileIndex`, the same
//! list and open path the app uses. The screen is not given a made-up listing.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, ElementId, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::file_index::{
    FileIndex, IndexCommand, IndexEvent, IndexStatus, ScanCancellation, ScanObserver,
};
use sovra_core::{Command, Event};
use sovra_files::LocalFileIndex;
use sovra_runtime::Client;
use sovra_ui::Shell;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Observer;

impl ScanObserver for Observer {
    fn cancellation(&self) -> Option<ScanCancellation> {
        None
    }

    fn progress(&self, _: &sovra_core::file_index::IndexedRoot) {}
}

fn reveal_and_click(window: &mut gpui_kit::Window, cx: &mut App, id: impl Into<ElementId>) {
    let id = id.into();
    for _ in 0..100 {
        window.render_frame(cx);
        let target = window.find(id.clone());
        let bounds = target.bounds();
        let viewport = window.find("sovra-knowledge-view").bounds();
        if target.visible() && bounds.top() >= viewport.top() && bounds.bottom() < viewport.bottom()
        {
            window.click(id, cx);
            return;
        }
        let delta = if bounds.top() < viewport.top() {
            120.
        } else {
            -120.
        };
        window.scroll(
            "sovra-knowledge-view",
            ScrollDelta::Pixels(point(px(0.), px(delta))),
            cx,
        );
    }
    panic!("control did not become visible: {id:?}");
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
    panic!("the page of the folders did not ask for what it shows");
}

#[gpui_kit::test]
fn knowledge_files_surface_shows_a_real_folder(cx: &mut TestAppContext) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "sovra-files-surface-{}-{nanos}",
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

    let store = LocalFileIndex::new(fixture.0.join("index"));
    let root = store.add_root(&source).expect("add");
    store.set_auto_refresh(&root.id, false).expect("no watcher");
    let scanned = store.scan(&root.id, &Observer).expect("scan");
    assert_eq!(scanned.status, IndexStatus::Ready, "{:?}", scanned.issues);
    let roots = store.list().expect("folders");

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(1100.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    events
        .send_blocking(Event::FileIndex(IndexEvent::Roots(roots)))
        .expect("roots");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.click("nav-knowledge", cx);
        crate::knowledge_support::open(window, "knowledge-files", cx);
        reveal_and_click(window, cx, "browse-all-indexed-files");
    })
    .expect("open files");

    let Command::FileIndex(IndexCommand::Browse { request_id, query }) =
        take_command(&commands, |command| {
            matches!(command, Command::FileIndex(IndexCommand::Browse { .. }))
        })
    else {
        panic!("browse");
    };
    let page = store.catalogue(&query).expect("list");
    events
        .send_blocking(Event::FileIndex(IndexEvent::Browsed {
            request_id,
            result: Ok(page),
        }))
        .expect("browsed");
    cx.run_until_parked();

    let mut hello_at = None;
    let mut names = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("index-inventory-empty").is_none(),
            "empty listing shown for a folder that has files"
        );
        let mut index = 0usize;
        while let Some(row) = window.try_find(("index-inventory-path", index)) {
            let name = row.label().unwrap_or("").to_owned();
            if name == "notes/hello.txt" {
                hello_at = Some(index);
            }
            names.push(name);
            index += 1;
        }
        let hello_at = hello_at.expect("hello row");
        reveal_and_click(window, cx, ("inspect-index-file", hello_at));
    })
    .expect("rows");
    names.sort_unstable();
    assert_eq!(names, ["keep.txt", "notes/hello.txt"]);

    let Command::FileIndex(IndexCommand::Preview {
        request_id,
        reference,
    }) = take_command(&commands, |command| {
        matches!(command, Command::FileIndex(IndexCommand::Preview { .. }))
    })
    else {
        panic!("preview");
    };
    let opened = store.read(&reference).expect("open");
    events
        .send_blocking(Event::FileIndex(IndexEvent::Previewed {
            request_id,
            result: Ok(opened.clone()),
        }))
        .expect("previewed");
    cx.run_until_parked();
    let shown = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window
                .find("index-preview-text")
                .label()
                .unwrap_or("")
                .to_owned()
        })
        .expect("preview text");
    // Sovra keeps a heading of its own before the words, for the AI it asks. A
    // person sees the words of the file, and every one of them as it was read.
    assert!(opened.text.starts_with("Source: notes/hello.txt\n"));
    assert_eq!(
        shown,
        std::fs::read_to_string(source.join("notes/hello.txt")).expect("the file itself")
    );
    assert_eq!(
        std::fs::read_to_string(source.join("notes/hello.txt")).expect("hello bytes"),
        "hello from disk\n"
    );
    assert_eq!(
        std::fs::read_to_string(source.join("keep.txt")).expect("keep bytes"),
        "leave me\n"
    );
    assert_eq!(
        std::fs::read_to_string(&outside).expect("secret bytes"),
        "secret\n"
    );
}
