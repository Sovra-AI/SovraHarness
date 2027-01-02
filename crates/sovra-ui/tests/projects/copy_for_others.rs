//! What a one-time copy says about chats and saved work that the chosen people have not
//! seen the words of.

use sovra_core::ChatMessage;
use sovra_core::artifacts::{Artifact, ArtifactDraft, ArtifactEvent, ArtifactSource};
use sovra_core::chat_group::{FromGroup, SeenBy, ShareTo, Who};
use sovra_core::chat_history::ChatThread;
use sovra_core::group::{GroupId, PersonId, Space};

use super::*;

const WORK: GroupId = GroupId([77; 32]);
const FAMILY_ROW: usize = 0;
const WORK_ROW: usize = 1;

fn familys(seen_by: SeenBy) -> FromGroup {
    FromGroup {
        group: family().group,
        seen_by,
    }
}

fn chat(id: &str, at: i64, from: Option<FromGroup>) -> ChatThread {
    let mut thread = ChatThread::new(id, Timestamp(at));
    thread.title = id.into();
    thread.last_message_preview = "Which tiles?".into();
    let mut question = ChatMessage::user("ask", "Which tiles?", "");
    if let Some(from) = from {
        question.mark_from(from);
    }
    let answer = ChatMessage::assistant("answer", "The blue ones.", "", Vec::new());
    thread.messages = vec![question, answer];
    thread
}

fn saved_in(chat: &str, id: &str, from: Option<FromGroup>) -> Artifact {
    let mut source = ArtifactSource {
        session_id: chat.into(),
        ..ArtifactSource::default()
    };
    source.mark_from(from);
    let draft = ArtifactDraft {
        title: id.into(),
        kind: ArtifactKind::Document,
        language: String::new(),
        content: "Blue tiles".into(),
        source,
    };
    Artifact::from_draft(id.into(), draft, Timestamp(5))
}

/// The kitchen with a chat and something saved of each kind, and its **Share** page open.
fn sharing(cx: &mut TestAppContext, from: FromGroup) -> Page {
    sharing_called(cx, from, "")
}

/// The same with `more` at the end of what the chat and the saved list about tiles are
/// called.
fn sharing_called(cx: &mut TestAppContext, from: FromGroup, more: &str) -> Page {
    let mut project = kitchen();
    project.chats = vec!["paint".into(), "tiles".into()];
    let page = open(cx, 1280., 1600., vec![project]);
    let mut tiles = chat("tiles", 8, Some(from));
    tiles.title += more;
    let mut list = saved_in("tiles", "Tile list", Some(from));
    list.title += more;
    in_family(&page, cx, Vec::new());
    let home = family_projects(vec![]);
    let mut work = home.clone();
    work.audience.id = WORK;
    work.audience.name = "Work".into();
    work.audience.others = vec![(PersonId([70; 32]), "Boss".into())];
    group_tells(&page, cx, GroupEvent::ProjectGroups(vec![home, work]));
    for event in [
        Event::ChatHistoryLoaded {
            threads: vec![chat("paint", 9, None), tiles],
        },
        Event::Artifacts(ArtifactEvent::Loaded(vec![
            saved_in("paint", "Paint list", None),
            list,
        ])),
    ] {
        (page.events.send_blocking(event)).expect("the shell listens");
    }
    settle(cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-share");
    page.asked();
    page
}

fn said(page: &Page, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> String {
    let id = id.into();
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        (window.find(id).label().unwrap_or_default()).to_owned()
    })
    .expect("window open")
}

fn ticked(page: &Page, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> bool {
    let id = id.into();
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.find(id).checked() == Some(true)
    })
    .expect("window open")
}

/// Regression: a chat written with Family's notes stood among the others in a copy for
/// Work, and **Saved work** took what was written with them along.
#[gpui_kit::test]
fn what_work_has_not_seen_stands_apart_and_says_why(cx: &mut TestAppContext) {
    let page = sharing(cx, familys(SeenBy::Everyone));
    page.click(cx, ("project-share-group", WORK_ROW));
    assert_eq!(
        said(&page, cx, ("project-share-not-seen", 0usize)),
        "These were written with what Family shares. Work has not seen that. Tick the ones you \
         want to send anyway."
    );
    assert_eq!(said(&page, cx, "project-share-saved"), "Saved work (1)");
    assert!(!page.shows(cx, ("project-share-chat", 1usize)));
    let apart = [
        ("project-share-anyway", 0usize),
        ("project-share-anyway", 1usize),
    ];
    assert_eq!(
        apart.map(|id| said(&page, cx, id)),
        ["Saved work: Tile list", "Chat: tiles"]
    );
    assert_eq!(apart.map(|id| ticked(&page, cx, id)), [false, false]);

    page.click(cx, "project-share-another");
    page.click(cx, ("project-share-group", FAMILY_ROW));
    assert!(!page.shows(cx, ("project-share-not-seen", 0usize)));
    assert_eq!(said(&page, cx, "project-share-saved"), "Saved work (2)");
    assert!(page.shows(cx, ("project-share-chat", 1usize)));
}

/// What **See what they get** asks for. The answer is that it cannot be read, so that the
/// ticks are there again.
fn prepared(page: &Page, cx: &mut TestAppContext) -> (ShareTo, bool, Vec<String>, Vec<String>) {
    page.asked();
    page.click(cx, "project-share-prepare");
    let mut asked = page.asked();
    let (
        Some(ProjectCommand::PrepareShare {
            to,
            saved,
            chats,
            anyway,
            ..
        }),
        true,
    ) = (asked.pop(), asked.is_empty())
    else {
        panic!("one copy is asked for");
    };
    let answer = ProjectEvent::Failed {
        id: Some("kitchen".into()),
        message: "Part of this project could not be read.".into(),
    };
    page.tell(cx, answer);
    (to, saved, chats, anyway.into_iter().collect())
}

#[gpui_kit::test]
fn what_was_ticked_for_work_anyway_is_named_apart(cx: &mut TestAppContext) {
    let page = sharing(cx, familys(SeenBy::Everyone));
    page.click(cx, ("project-share-group", WORK_ROW));
    let to = ShareTo {
        group: WORK,
        who: Who::Everyone,
    };
    page.click(cx, "project-share-saved");
    page.click(cx, ("project-share-chat", 0usize));
    page.click(cx, ("project-share-anyway", 0usize));
    page.click(cx, ("project-share-anyway", 1usize));
    page.click(cx, ("project-share-anyway", 1usize));
    assert_eq!(
        prepared(&page, cx),
        (to, true, vec!["paint".into()], vec!["Tile list".into()])
    );
}

/// What Mum and Dad alone have seen is among the others for Dad. A tick for him is none for
/// everyone, and comes back with him.
#[gpui_kit::test]
fn a_tick_is_for_the_people_it_was_made_for(cx: &mut TestAppContext) {
    let (mum, dad) = {
        let home = family_projects(vec![]).audience;
        (home.person, home.others[0].0)
    };
    let few = familys(SeenBy::Only(Space::pair(mum, dad)));
    let page = sharing(cx, few);
    page.click(cx, ("project-share-group", FAMILY_ROW));
    let why = said(&page, cx, ("project-share-not-seen", 0usize));
    assert!(
        why.contains("only some people in Family have seen"),
        "{why}"
    );
    page.click(cx, ("project-share-anyway", 0usize));

    page.click(cx, ("project-share-person", 0usize));
    assert!(!page.shows(cx, ("project-share-not-seen", 0usize)));
    page.click(cx, ("project-share-chat", 1usize));
    let to_dad = ShareTo {
        group: family().group,
        who: Who::Person(dad),
    };
    let asked = prepared(&page, cx);
    assert_eq!(asked, (to_dad, false, vec!["tiles".into()], Vec::new()));

    page.click(cx, "project-share-everyone");
    for id in [0usize, 1] {
        assert!(!ticked(&page, cx, ("project-share-anyway", id)), "{id}");
    }
    let everyone = ShareTo {
        who: Who::Everyone,
        ..to_dad
    };
    assert_eq!(
        prepared(&page, cx),
        (everyone, false, Vec::new(), Vec::new())
    );
}

#[gpui_kit::test]
fn the_reason_and_its_ticks_fit_every_window_and_text_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (640., 420., 200), (2560., 1440., 100)] {
        let long = " for the kitchen, the hall and the bathroom upstairs, with everybody's wishes";
        let page = sharing_called(cx, familys(SeenBy::Everyone), long);
        page.click(cx, ("project-share-group", WORK_ROW));
        cx.simulate_window_resize(page.window.into(), size(px(width), px(height)));
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        settle(cx);
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            let area = window.find("projects-page").bounds();
            let parts: [gpui_kit::ElementId; 4] = [
                ("project-share-not-seen", 0usize).into(),
                ("project-share-anyway", 0usize).into(),
                ("project-share-anyway", 1usize).into(),
                "project-share-prepare".into(),
            ];
            for id in parts {
                for _ in 0..120 {
                    if window.find(id.clone()).bounds().bottom() <= area.bottom() {
                        break;
                    }
                    let down = gpui_kit::point(px(0.), px(-40.));
                    window.scroll("projects-page", gpui_kit::ScrollDelta::Pixels(down), cx);
                    window.render_frame(cx);
                }
                let item = window.find(id.clone()).bounds();
                assert!(
                    item.left() >= area.left()
                        && item.right() <= area.right() + px(1.)
                        && item.bottom() <= area.bottom() + px(1.),
                    "{width}x{height}@{scale}: {id} {item:?} in {area:?}"
                );
            }
        })
        .expect("window open");
    }
}
