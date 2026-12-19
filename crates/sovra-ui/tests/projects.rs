//! Projects, end to end through the shell with a scripted runtime.

use std::path::PathBuf;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};
use sovra_core::artifacts::ArtifactKind;
use sovra_core::group::{
    DetailStatus, GroupCommand, GroupEvent, GroupProblem, OpHash, SharedArtifact,
};
use sovra_core::models::InterfaceScale;
use sovra_core::projects::{
    JoinedProject, Project, ProjectBook, ProjectCommand, ProjectEvent, ProjectSource,
    SHARED_PROJECT, SourceKind,
};
use sovra_core::{Command, Event, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

use crate::groups::{MUM, dads_list, family};
use crate::nav::click_in_sidebar;

struct Page {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

fn open(cx: &mut TestAppContext, width: f32, height: f32, projects: Vec<Project>) -> Page {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let page = Page {
        window,
        shell: shell.expect("headless test fixture is available"),
        commands,
        events,
    };
    page.tell(cx, ProjectEvent::Loaded(projects));
    page
}

impl Page {
    fn tell(&self, cx: &mut TestAppContext, event: ProjectEvent) {
        self.events
            .send_blocking(Event::Projects(event))
            .expect("headless test fixture is available");
        settle(cx);
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(id.clone()).visible(), "{id:?} is not on screen");
            window.click(id, cx);
            window.render_frame(cx);
        })
        .expect("headless test fixture is available");
        settle(cx);
    }

    fn type_text(&self, cx: &mut TestAppContext, id: &'static str, text: &str) {
        self.click(cx, id);
        cx.update_window(self.window.into(), |_, window, cx| {
            window.input(text, cx);
            window.render_frame(cx);
        })
        .expect("headless test fixture is available");
    }

    fn asked(&self) -> Vec<ProjectCommand> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Projects(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn shows(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> bool {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .expect("headless test fixture is available")
    }

    fn go(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            click_in_sidebar(window, "nav-projects", cx);
            window.render_frame(cx);
        })
        .expect("headless test fixture is available");
        settle(cx);
    }
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn kitchen() -> Project {
    let mut book = ProjectBook::default();
    book.create("kitchen", "Kitchen refit", Timestamp(1))
        .expect("headless test fixture is available");
    let source = |path: &str, kind, on| ProjectSource {
        path: PathBuf::from(path),
        kind,
        on,
        shared: false,
    };
    book.add_sources(
        "kitchen",
        None,
        vec![
            source("/home/ann/Kitchen quotes", SourceKind::Folder, true),
            source("/data/projects/kitchen/plan.pdf", SourceKind::File, true),
            source("/data/projects/kitchen/Sizes.md", SourceKind::Note, false),
        ],
        Timestamp(2),
    )
    .expect("headless test fixture is available")
}

#[gpui_kit::test]
fn a_name_is_enough_to_start_a_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., Vec::new());
    page.go(cx);
    page.asked();
    page.type_text(cx, "project-name-input", "Kitchen refit");
    page.click(cx, "project-create");
    let asked = page.asked();
    let Some(ProjectCommand::Create { id, name, chat }) = asked.first().cloned() else {
        panic!("{asked:?}");
    };
    assert_eq!((name.as_str(), chat), ("Kitchen refit", None));

    let mut book = ProjectBook::default();
    let project = book.create(&id, &name, Timestamp(5)).unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(page.shows(cx, "project-title"), "the new project opens");
    assert!(page.shows(cx, "project-empty"));
    for quiet in ["project-sources", "project-chats", "project-saved"] {
        assert!(!page.shows(cx, quiet), "{quiet} appears only when used");
    }

    // A chat started here is in the project before anything is sent.
    page.click(cx, "project-new-chat");
    let asked = page.asked();
    let session = page
        .shell
        .read_with(cx, |shell, _| shell.workspace().session_id.clone());
    assert!(
        asked.contains(&ProjectCommand::AddChat {
            id,
            session_id: session
        }),
        "{asked:?}"
    );
    assert!(page.shows(cx, "chat-project-strip"));
}

#[gpui_kit::test]
fn a_failed_create_keeps_the_typed_name(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., Vec::new());
    page.go(cx);
    page.type_text(cx, "project-name-input", "Italy");
    page.click(cx, "project-create");
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: None,
            message: "The disk is full.".into(),
        },
    );
    assert!(page.shows(cx, "projects-notice"));
    page.asked();
    page.click(cx, "project-create");
    assert!(
        matches!(page.asked().first(), Some(ProjectCommand::Create { name, .. }) if name == "Italy")
    );
}

#[gpui_kit::test]
fn things_can_be_switched_off_and_removed(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    page.click(cx, ("project-source-on", 0usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::SetSourceOn {
            id: "kitchen".into(),
            path: "/home/ann/Kitchen quotes".into(),
            on: false
        }]
    );
    page.click(cx, ("project-source-remove", 1usize));
    assert_eq!(page.asked(), [], "removing asks once more");
    page.click(cx, ("project-source-remove", 1usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::RemoveSource {
            id: "kitchen".into(),
            path: "/data/projects/kitchen/plan.pdf".into()
        }]
    );
}

#[gpui_kit::test]
fn a_note_is_written_inside_the_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-add");
    page.click(cx, "project-add-note");
    page.type_text(cx, "project-note-text", "Colours");
    page.asked();
    page.click(cx, "project-note-save");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddNote {
            id: "kitchen".into(),
            title: "Colours".into(),
            text: "Colours".into()
        }]
    );
}

#[gpui_kit::test]
fn deleting_asks_twice_and_can_be_undone(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    page.click(cx, "project-more");
    page.click(cx, "project-delete");
    assert_eq!(page.asked(), []);
    page.click(cx, "project-delete");
    assert_eq!(
        page.asked(),
        [ProjectCommand::Delete {
            id: "kitchen".into()
        }]
    );
    let mut book = ProjectBook::new(vec![kitchen()]);
    let deleted = book.delete("kitchen", Timestamp(9)).unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(deleted)));
    assert!(!page.shows(cx, ("project-card", 0usize)));
    page.click(cx, "projects-deleted");
    page.click(cx, ("project-restore", 0usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::Restore {
            id: "kitchen".into()
        }]
    );
}

fn drop_photo(page: &Page, cx: &mut TestAppContext, on: &'static str) {
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let at = window.find(on).bounds().center();
        let paths = gpui_kit::ExternalPaths(["/home/ann/tiles.jpg".into()].into_iter().collect());
        window.dispatch_event(
            gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Entered {
                position: at,
                paths,
            }),
            cx,
        );
        window.dispatch_event(
            gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Submit { position: at }),
            cx,
        );
    })
    .expect("window open");
    settle(cx);
}

/// A file dragged in from another program, arriving the way the system sends
/// it: first over the window, then let go.
fn drag_photo_in(page: &Page, cx: &mut TestAppContext, on: &'static str) {
    let at = cx
        .update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let at = window.find(on).bounds().center();
            let paths =
                gpui_kit::ExternalPaths(["/home/ann/tiles.jpg".into()].into_iter().collect());
            window.dispatch_event(
                gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Entered {
                    position: at,
                    paths,
                }),
                cx,
            );
            at
        })
        .expect("window open");
    settle(cx);
    cx.update_window(page.window.into(), |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Submit { position: at }),
            cx,
        );
    })
    .expect("window open");
    settle(cx);
}

#[gpui_kit::test]
fn a_file_dropped_straight_after_typing_is_still_added(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    // The last thing the person did was press a key, with the pointer elsewhere.
    press(&page, cx, "escape");
    drag_photo_in(&page, cx, "projects-page");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddPaths {
            id: "kitchen".into(),
            paths: vec!["/home/ann/tiles.jpg".into()],
        }]
    );
}

#[gpui_kit::test]
fn a_file_dropped_on_a_chat_straight_after_typing_is_still_taken(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-new-chat");
    page.asked();
    press(&page, cx, "h");
    drag_photo_in(&page, cx, "sovra-chat-main");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddPaths {
            id: "kitchen".into(),
            paths: vec!["/home/ann/tiles.jpg".into()],
        }]
    );
}

#[gpui_kit::test]
fn files_dropped_on_a_project_chat_join_the_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-new-chat");
    page.asked();
    drop_photo(&page, cx, "sovra-chat-main");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddPaths {
            id: "kitchen".into(),
            paths: vec!["/home/ann/tiles.jpg".into()]
        }]
    );
}

#[gpui_kit::test]
fn files_dropped_on_the_message_box_go_with_that_message_only(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-new-chat");
    while page.commands.try_recv().is_ok() {}
    drop_photo(&page, cx, "chat-composer-input");
    let sent: Vec<_> = std::iter::from_fn(|| page.commands.try_recv().ok()).collect();
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::Files(_))),
        "{sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::Projects(_))),
        "{sent:?}"
    );
}

#[gpui_kit::test]
fn the_chat_says_what_it_uses_and_lets_the_person_choose(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    assert!(
        !page.shows(cx, "chat-project-strip"),
        "an ordinary chat says nothing about projects"
    );
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-new-chat");
    page.asked();
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let label = window
            .find("chat-project-strip")
            .label()
            .unwrap_or_default()
            .to_string();
        assert!(
            label.contains("Kitchen refit") && label.contains("Using 2 things"),
            "{label}"
        );
    })
    .unwrap();
    page.click(cx, "chat-project-using");
    page.click(cx, ("project-source-on", 2usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::SetSourceOn {
            id: "kitchen".into(),
            path: "/data/projects/kitchen/Sizes.md".into(),
            on: true
        }]
    );
}

#[gpui_kit::test]
fn the_page_fits_every_window_and_text_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let page = open(cx, width, height, vec![kitchen()]);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        cx.update_window(page.window.into(), |_, window, cx| {
            page.shell
                .update(cx, |shell, cx| shell.select_tab(NavTab::Projects, cx));
            window.render_frame(cx);
            let area = window.find("projects-page").bounds();
            for id in ["project-create", "project-name-input"] {
                let item = window.find(id).bounds();
                assert!(
                    item.left() >= area.left() && item.right() <= area.right(),
                    "{width}x{height}@{scale}: {id} {item:?} in {area:?}"
                );
            }
            window.scroll(
                "projects-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
                cx,
            );
            window.render_frame(cx);
            window.click(("project-card", 0usize), cx);
            window.render_frame(cx);
            window.click("project-more", cx);
            window.render_frame(cx);
            for id in ["project-new-chat", "project-add", "project-delete"] {
                let item = window.find(id).bounds();
                assert!(
                    item.left() >= area.left() && item.right() <= area.right(),
                    "{width}x{height}@{scale}: {id} {item:?} in {area:?}"
                );
            }
        })
        .unwrap();
    }
}

fn group_tells(page: &Page, cx: &mut TestAppContext, event: GroupEvent) {
    page.events
        .send_blocking(Event::Group(Box::new(event)))
        .expect("headless test fixture is available");
    settle(cx);
}

fn in_family(page: &Page, cx: &mut TestAppContext, shared: Vec<SharedArtifact>) {
    group_tells(
        page,
        cx,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_tells(page, cx, GroupEvent::Artifacts(shared));
}

#[gpui_kit::test]
fn sharing_shows_the_exact_text_before_anything_is_sent(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 1600., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-share");
    assert!(
        page.shows(cx, "project-share-groups"),
        "without a group it says how to get one"
    );

    in_family(&page, cx, Vec::new());
    page.asked();
    page.click(cx, "project-share-prepare");
    assert!(matches!(
        page.asked().as_slice(),
        [ProjectCommand::PrepareShare { id, chats, saved: true, .. }] if id == "kitchen" && chats.is_empty()
    ));
    page.tell(
        cx,
        ProjectEvent::ShareReady {
            id: "kitchen".into(),
            text: "# Kitchen refit".into(),
        },
    );
    assert!(page.shows(cx, "project-share-preview"));
    // Changing the project drops a preview that no longer matches it.
    let mut book = ProjectBook::new(vec![kitchen()]);
    let renamed = book
        .rename("kitchen", "Kitchen refit", Timestamp(20))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(renamed)));
    assert!(!page.shows(cx, "project-share-preview"));
    page.tell(
        cx,
        ProjectEvent::ShareReady {
            id: "kitchen".into(),
            text: "# Kitchen refit".into(),
        },
    );
    while page.commands.try_recv().is_ok() {}
    page.click(cx, "project-share-send");
    let sent = std::iter::from_fn(|| page.commands.try_recv().ok())
        .find_map(|command| match command {
            Command::Group(GroupCommand::ShareArtifact {
                title,
                language,
                content,
                local_id,
                with,
                ..
            }) => Some((title, language, content, local_id, with)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        sent,
        (
            "Kitchen refit".into(),
            SHARED_PROJECT.into(),
            "# Kitchen refit".into(),
            "kitchen".into(),
            None
        )
    );
    group_tells(
        &page,
        cx,
        GroupEvent::Problem(GroupProblem::Other("Disk full".into())),
    );
    assert!(page.shows(cx, "projects-notice"), "a failed share says so");
    assert!(
        page.shows(cx, "project-share-send"),
        "and can be tried again"
    );
}

#[gpui_kit::test]
fn a_project_from_the_group_is_added_and_kept_up_to_date(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 1600., Vec::new());
    let shared = SharedArtifact {
        id: OpHash([6; 32]),
        title: "Trip to Rome".into(),
        kind: ArtifactKind::Document,
        language: SHARED_PROJECT.into(),
        content: "# Trip to Rome".into(),
        ..dads_list()
    };
    in_family(&page, cx, vec![dads_list(), shared.clone()]);
    page.go(cx);
    page.asked();
    page.click(cx, ("project-join", 0usize));
    let asked = page.asked();
    let [
        ProjectCommand::Join {
            id,
            name,
            by,
            shared: version,
            text,
        },
    ] = asked.as_slice()
    else {
        panic!("{asked:?}");
    };
    assert_eq!((name.as_str(), by.as_str()), ("Trip to Rome", "Dad"));
    assert_eq!(text, "# Trip to Rome");

    let mut book = ProjectBook::default();
    book.create(id, name, Timestamp(5)).unwrap();
    let joined = book
        .set_joined(
            id,
            std::path::Path::new("/data/projects/rome"),
            JoinedProject {
                shared: version.clone(),
                by: by.clone(),
                note: "/data/projects/rome/From Dad.md".into(),
                written: String::new(),
            },
            Timestamp(6),
        )
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(joined)));
    assert!(page.shows(cx, "project-title"));
    assert!(!page.shows(cx, "project-newer"));

    let newer = SharedArtifact {
        id: OpHash([7; 32]),
        content: "# Trip to Rome, day two".into(),
        replaces: vec![shared.id],
        shared_at: Timestamp(9),
        ..shared.clone()
    };
    let old = SharedArtifact {
        status: DetailStatus::Replaced { by: vec![newer.id] },
        ..shared
    };
    group_tells(&page, cx, GroupEvent::Artifacts(vec![newer, old]));
    page.click(cx, "project-get-newer");
    assert!(
        matches!(page.asked().as_slice(), [ProjectCommand::Join { id: same, text, .. }] if same == id && text.ends_with("day two"))
    );
}

#[gpui_kit::test]
fn pressing_projects_again_goes_back_to_all_of_them(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    assert!(page.shows(cx, "project-title"));
    page.go(cx);
    assert!(page.shows(cx, ("project-card", 0usize)));
}

#[gpui_kit::test]
fn a_shared_project_says_who_has_it(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 1600., vec![kitchen()]);
    let mine = SharedArtifact {
        title: "Kitchen refit".into(),
        language: SHARED_PROJECT.into(),
        author: MUM,
        origin: "kitchen".into(),
        ..dads_list()
    };
    in_family(&page, cx, vec![mine]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-share");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let audience = window.find("project-share-audience");
        assert_eq!(audience.label(), Some("Shared with: Everyone in Family"));
    })
    .unwrap();
}

fn garden() -> Project {
    let mut book = ProjectBook::default();
    book.create("garden", "Garden", Timestamp(3))
        .expect("headless test fixture is available")
}

fn open_card(page: &Page, cx: &mut TestAppContext, name: &str) {
    let label = format!("Open the project {name}");
    let index = (0..2usize)
        .find(|index| {
            cx.update_window(page.window.into(), |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(("project-card", *index))
                    .is_some_and(|card| card.label() == Some(label.as_str()))
            })
            .expect("headless test fixture is available")
        })
        .expect("the project is listed");
    page.click(cx, ("project-card", index));
}

fn press(page: &Page, cx: &mut TestAppContext, key: &str) {
    cx.simulate_keystrokes(page.window.into(), key);
    settle(cx);
}

#[gpui_kit::test]
fn tab_reaches_a_project_that_was_just_opened(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    assert!(page.shows(cx, "project-title"));
    // The card that was pressed is gone; the keyboard still has somewhere to start.
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("tab", cx);
        assert_eq!(
            window.find("project-back").focused(),
            Some(true),
            "Tab lands on the page's first control"
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn tab_reaches_a_project_opened_from_its_chat(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-new-chat");
    page.click(cx, "chat-project-open");
    assert!(page.shows(cx, "project-title"));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("tab", cx);
        assert_eq!(window.find("project-back").focused(), Some(true));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn tab_still_works_after_a_panel_closes(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-add");
    page.click(cx, "project-add-note");
    page.click(cx, "project-note-cancel");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("tab", cx);
        assert_eq!(window.find("project-back").focused(), Some(true));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn typing_in_a_filled_box_carries_on_from_the_end(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-more");
    page.click(cx, "project-rename");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input(" two", cx);
        window.render_frame(cx);
    })
    .expect("window open");
    page.asked();
    press(&page, cx, "enter");
    let asked = page.asked();
    assert!(
        matches!(asked.first(), Some(ProjectCommand::Rename { name, .. }) if name == "Kitchen refit two"),
        "{asked:?}"
    );
}

#[gpui_kit::test]
fn a_screen_reader_is_told_which_page_the_keyboard_landed_on(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("projects-page").label(), Some("Projects"));
    })
    .expect("window open");
    page.click(cx, ("project-card", 0usize));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let landed = window.find("projects-page");
        assert_eq!(landed.focused(), Some(true), "the page holds the keyboard");
        assert_eq!(landed.label(), Some("The project Kitchen refit"));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn putting_a_chat_in_a_project_keeps_the_cursor_in_the_name_box(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    let mut thread = sovra_core::chat_history::ChatThread::new("tiles", Timestamp(1));
    thread.title = "Tiles".into();
    thread.last_message_preview = "Which tiles?".into();
    thread.messages = vec![sovra_core::ChatMessage::user("ask", "Which tiles?", "")];
    page.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .expect("headless test fixture is available");
    settle(cx);
    // A project is still open when the person files a chat from the sidebar.
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        // A row shows its actions once it is the chat on screen.
        click_in_sidebar(window, ("chat-thread-row", 0usize), cx);
        window.render_frame(cx);
        let row = 0usize;
        click_in_sidebar(window, ("chat-thread-project-move", row), cx);
        window.render_frame(cx);
        window.render_frame(cx);
        window.input("Bathroom", cx);
        window.render_frame(cx);
    })
    .expect("window open");
    press(&page, cx, "enter");
    let asked = page.asked();
    assert!(
        matches!(asked.first(), Some(ProjectCommand::Create { name, chat: Some(chat), .. }) if name == "Bathroom" && chat == "tiles"),
        "{asked:?}"
    );
}

#[gpui_kit::test]
fn enter_creates_the_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., Vec::new());
    page.go(cx);
    page.asked();
    page.type_text(cx, "project-name-input", "Trip to Rome");
    press(&page, cx, "enter");
    let asked = page.asked();
    assert!(
        matches!(asked.first(), Some(ProjectCommand::Create { name, .. }) if name == "Trip to Rome"),
        "{asked:?}"
    );
}

#[gpui_kit::test]
fn a_note_that_was_not_kept_is_still_there_to_try_again(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-add");
    page.click(cx, "project-add-note");
    page.type_text(cx, "project-note-text", "Tiles are 60 by 60");
    page.asked();
    page.click(cx, "project-note-save");
    let asked = page.asked();
    assert!(
        matches!(asked.as_slice(), [ProjectCommand::AddNote { text, .. }] if text == "Tiles are 60 by 60"),
        "{asked:?}"
    );
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "The note could not be saved.".into(),
        },
    );
    page.tell(
        cx,
        ProjectEvent::NoteAnswered {
            id: "kitchen".into(),
            kept: false,
        },
    );
    assert!(page.shows(cx, "project-note-panel"), "the note box is back");
    // Saving again sends the same words: nothing was thrown away.
    page.click(cx, "project-note-save");
    let again = page.asked();
    assert!(
        matches!(again.as_slice(), [ProjectCommand::AddNote { text, .. }] if text == "Tiles are 60 by 60"),
        "{again:?}"
    );
    page.tell(
        cx,
        ProjectEvent::Added {
            id: "kitchen".into(),
            added: 1,
            problems: Vec::new(),
        },
    );
    // Something else going wrong in the project is not taken for the note.
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "This project has too many chats.".into(),
        },
    );
    assert!(!page.shows(cx, "project-note-panel"));
    page.tell(
        cx,
        ProjectEvent::NoteAnswered {
            id: "kitchen".into(),
            kept: true,
        },
    );
    assert!(!page.shows(cx, "project-note-panel"));
    page.click(cx, "project-add");
    page.click(cx, "project-add-note");
    page.asked();
    page.click(cx, "project-note-save");
    assert_eq!(
        page.asked(),
        [],
        "the kept note's words are gone from the box"
    );
}

#[gpui_kit::test]
fn a_note_begun_in_one_project_is_not_saved_in_another(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen(), garden()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-add");
    page.click(cx, "project-add-note");
    page.type_text(cx, "project-note-text", "Kitchen secret");
    page.click(cx, "project-note-cancel");
    page.click(cx, "project-back");
    open_card(&page, cx, "Garden");
    assert!(
        !page.shows(cx, "project-note-panel"),
        "nothing is left open"
    );
    page.click(cx, "project-add");
    page.click(cx, "project-add-note");
    page.asked();
    page.click(cx, "project-note-save");
    assert_eq!(page.asked(), [], "the other project's words did not follow");
}

#[gpui_kit::test]
fn rename_can_be_cancelled_and_escape_closes_what_is_open(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-more");
    page.click(cx, "project-rename");
    assert!(page.shows(cx, "project-rename-input"));
    page.click(cx, "project-rename-cancel");
    assert!(page.shows(cx, "project-title"));

    page.click(cx, "project-more");
    page.click(cx, "project-rename");
    press(&page, cx, "escape");
    assert!(page.shows(cx, "project-title"), "Escape leaves the rename");
    assert_eq!(page.asked(), [], "and nothing was changed");
}

#[gpui_kit::test]
fn a_drop_on_a_project_chat_is_answered_in_the_chat(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-new-chat");
    drop_photo(&page, cx, "sovra-chat-main");
    assert!(
        page.shows(cx, "chat-project-adding"),
        "it says it is adding"
    );
    page.tell(
        cx,
        ProjectEvent::Added {
            id: "kitchen".into(),
            added: 0,
            problems: vec!["tiles.jpg is too big to add.".into()],
        },
    );
    assert!(!page.shows(cx, "chat-project-adding"));
    assert!(
        page.shows(cx, "chat-project-notice"),
        "and why it was left out"
    );
    page.click(cx, "chat-project-notice-close");
    assert!(!page.shows(cx, "chat-project-notice"), "OK puts it away");

    // Something that went wrong elsewhere is not said in this chat.
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: None,
            message: "Use a name of at most 80 characters.".into(),
        },
    );
    assert!(!page.shows(cx, "chat-project-notice"));
}

#[gpui_kit::test]
fn a_shared_project_that_was_deleted_is_not_offered_again_as_new(cx: &mut TestAppContext) {
    let shared = SharedArtifact {
        id: OpHash([6; 32]),
        title: "Trip to Rome".into(),
        kind: ArtifactKind::Document,
        language: SHARED_PROJECT.into(),
        content: "# Trip to Rome".into(),
        ..dads_list()
    };
    let mut book = ProjectBook::default();
    book.create("rome", "Trip to Rome", Timestamp(5)).unwrap();
    book.set_joined(
        "rome",
        std::path::Path::new("/data/projects/rome"),
        JoinedProject {
            shared: shared.id.to_hex(),
            by: "Dad".into(),
            note: "/data/projects/rome/From Dad.md".into(),
            written: String::new(),
        },
        Timestamp(6),
    )
    .unwrap();
    let deleted = book.delete("rome", Timestamp(7)).unwrap();

    let page = open(cx, 1280., 1600., vec![deleted]);
    in_family(&page, cx, vec![shared]);
    page.go(cx);
    assert!(
        !page.shows(cx, ("project-join", 0usize)),
        "adding it again would make two of it"
    );
    assert!(page.shows(cx, "projects-deleted"), "it can be restored");
}
