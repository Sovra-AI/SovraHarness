//! Source names open inside the project. Only the latest request may populate the reader.
use super::*;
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
