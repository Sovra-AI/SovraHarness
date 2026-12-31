//! Source names open inside the project. Only the latest request may populate the reader.
use super::*;
use sovra_core::file_index::{IndexPassage, PassageRef};
use sovra_core::projects::SourceView;

#[gpui_kit::test]
fn read_a_note_ignore_late_replies_and_revoke_on_switch_off(cx: &mut TestAppContext) {
    let mut project = kitchen();
    project.sources[2].on = true;
    let page = open(cx, 1440., 1200., vec![project.clone()]);
    page.go(cx);
    open_card(&page, cx, &project.name);
    page.see(cx, "project-context");
    page.asked();
    let open_note = |cx: &mut TestAppContext| {
        page.click(cx, ("project-source-open", 2usize));
        let sent = page.asked();
        let [
            ProjectCommand::ReadSource {
                id, path, request, ..
            },
        ] = sent.as_slice()
        else {
            panic!("{sent:?}")
        };
        assert_eq!(id, "kitchen");
        assert_eq!(path, &project.sources[2].path);
        assert!(page.shows(cx, "project-reader-loading"));
        ProjectEvent::SourceRead {
            id: id.clone(),
            path: path.clone(),
            request: *request,
            result: Ok(Box::new(SourceView::Note(
                "# Sizes\n\nTiles are 60 by 60.".into(),
            ))),
        }
    };
    let old = open_note(cx);
    page.click(cx, "project-reader-back");
    let current = open_note(cx);
    page.tell(cx, old);
    assert!(!page.shows(cx, "project-reader-body"));
    page.tell(cx, current);
    assert!(page.shows(cx, "project-reader-body"));
    page.click(cx, "project-reader-format");
    assert!(page.shows(cx, "project-reader-plain"));
    project.sources[2].on = false;
    project.revision += 1;
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(!page.shows(cx, "project-reader-body"));
}

fn part(sent: &[ProjectCommand], ordinal: u32) -> ProjectEvent {
    let [
        ProjectCommand::ReadSource {
            id, path, request, ..
        },
    ] = sent
    else {
        panic!("{sent:?}")
    };
    ProjectEvent::SourceRead {
        id: id.clone(),
        path: path.clone(),
        request: *request,
        result: Ok(Box::new(SourceView::Part {
            passage: Box::new(IndexPassage {
                reference: PassageRef {
                    root_id: "root".into(),
                    file_id: "plan".into(),
                    version_id: "one".into(),
                    ordinal,
                },
                path: "plan.pdf".into(),
                text: format!("Part {ordinal} of the plan"),
                start_line: 1,
                end_line: 2,
                mime_type: "application/pdf".into(),
                note: None,
                observed_at: 1,
                modified_at: None,
            }),
            count: 2,
        })),
    }
}

#[gpui_kit::test]
fn the_reader_keeps_its_buttons_in_place_and_goes_back_one_step(cx: &mut TestAppContext) {
    let page = open(cx, 1440., 1200., vec![kitchen()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.see(cx, "project-context");
    page.asked();
    page.click(cx, ("project-source-open", 1usize));
    let first = part(&page.asked(), 0);
    page.tell(cx, first);
    let buttons = |cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            ["project-reader-prev", "project-reader-next"].map(|id| {
                let button = window.find(id);
                (button.bounds(), button.disabled() == Some(true))
            })
        })
        .expect("headless window is available")
    };
    let [previous, next] = buttons(cx);
    assert!(
        previous.1 && !next.1,
        "the first part has nothing before it"
    );
    page.click(cx, "project-reader-next");
    let second = part(&page.asked(), 1);
    page.tell(cx, second);
    let [then_previous, then_next] = buttons(cx);
    assert!(!then_previous.1 && then_next.1);
    assert_eq!(
        (previous.0, next.0),
        (then_previous.0, then_next.0),
        "a second press must not land on the other button"
    );
    press(&page, cx, "escape");
    assert!(
        page.shows(cx, "project-sources"),
        "Escape goes where the arrow goes"
    );
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "project-sources"));
}
