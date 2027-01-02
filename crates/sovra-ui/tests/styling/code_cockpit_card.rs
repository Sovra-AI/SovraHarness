//! The session in front on the Cockpit: its header and its decision card keep
//! inside the page at every size, and a finished copy is brought into the project
//! from its card.

use super::*;

/// Every part of the header and of an approval card, in reading order.
const PARTS: [&str; 12] = [
    "code-cockpit-focus",
    "code-cockpit-who",
    "code-cockpit-pill",
    "code-cockpit-place",
    "code-cockpit-goal",
    "code-cockpit-position",
    "code-cockpit-card",
    "code-cockpit-request",
    "code-cockpit-allow",
    "code-cockpit-always",
    "code-cockpit-instead",
    "code-cockpit-deny",
];

#[gpui_kit::test]
fn the_session_in_front_and_its_answers_fit_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (desk, _) = six(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, open_cockpit);
            desk.draw(cx, |window, cx| {
                let page = window.find("code-cockpit").bounds();
                for part in PARTS {
                    // Scrolled to where the page is shorter than its bands; never
                    // wider than the page.
                    reveal(window, "code-cockpit", part, cx);
                    let bounds = window.find(part).bounds();
                    assert!(
                        bounds.size.width <= page.size.width + px(1.),
                        "{part} is no wider than the page at {at:?}: {bounds:?} in {page:?}"
                    );
                }
                // After "Wants to run", which says the verb: it is said once.
                assert_eq!(
                    label(window, "code-cockpit-request"),
                    "the tests: npm test",
                    "the exact request is on the card at {at:?}"
                );
                assert_eq!(label(window, "code-cockpit-card-label"), "Wants to run");
                assert!(
                    label(window, "code-cockpit-allow").starts_with("Allow once: "),
                    "{at:?}: {}",
                    label(window, "code-cockpit-allow")
                );
                assert_eq!(label(window, "code-cockpit-position"), "Needs you 1 of 4");
                // What is read is capped on a wide page, and centred in it.
                let card = window.find("code-cockpit-card").bounds();
                let cap = design::tokens(cx)
                    .layout
                    .page_width
                    .to_pixels(window.rem_size());
                assert!(
                    card.size.width <= cap + px(1.),
                    "the card is no wider than a page is read at, at {at:?}: {card:?}"
                );
                if page.size.width > cap + px(64.) {
                    // Centred in what the rail beside it leaves of the page.
                    let edge = window
                        .try_find("code-cockpit-rail")
                        .map(|rail| rail.bounds())
                        .filter(|rail| rail.left() >= card.right())
                        .map_or(page.right(), |rail| rail.left());
                    let left = card.left() - page.left();
                    let right = edge - card.right();
                    assert!(
                        (left - right).abs() <= px(2.),
                        "the card is centred at {at:?}: {left:?} and {right:?}"
                    );
                }
            });
            none_sent(&desk, &format!("looking at the card at {at:?}"));
        }
    }
}

#[gpui_kit::test]
fn the_answers_stand_in_the_mockups_order(cx: &mut TestAppContext) {
    let desk = cockpit(cx, SIZES[2]);
    desk.draw(cx, |window, _| {
        let row = [
            "code-cockpit-allow",
            "code-cockpit-always",
            "code-cockpit-instead",
            "code-cockpit-deny",
        ]
        .map(|id| window.find(id).bounds());
        for pair in row.windows(2) {
            assert!(
                pair[0].right() <= pair[1].left() + px(1.)
                    && (pair[0].center().y - pair[1].center().y).abs() <= px(1.),
                "one row, in order: {pair:?}"
            );
        }
        // Deny stands apart at the far end of the card.
        let actions = window.find("code-cockpit-actions").bounds();
        assert!((actions.right() - row[3].right()).abs() <= px(2.));
        assert!(row[3].left() - row[2].right() > px(24.));
        // The header is over the card, the request inside it over the answers.
        let focus = window.find("code-cockpit-focus").bounds();
        let card = window.find("code-cockpit-card").bounds();
        let request = window.find("code-cockpit-request").bounds();
        assert!(focus.bottom() <= card.top());
        assert!(request.bottom() <= row[0].top());
    });
}

#[gpui_kit::test]
fn ready_offers_bring_into_project_for_a_copy(cx: &mut TestAppContext) {
    for at in SIZES {
        let (desk, _) = six(cx, at);
        desk.deliver(
            CodeEvent::CopyChanges {
                session_id: "four".into(),
                files: vec!["src/photos.html".into()],
            },
            cx,
        );
        desk.draw(cx, open_cockpit);
        desk.draw(cx, |window, cx| {
            see_seat(window, "four", cx);
            window.click(seat("four"), cx);
        });
        desk.drain();
        desk.draw(cx, |window, cx| {
            assert_eq!(label(window, "code-cockpit-card-label"), "Finished");
            reveal(window, "code-cockpit", "code-bring-in-open-four", cx);
            window.click("code-bring-in-open-four", cx);
        });
        assert!(
            !desk
                .drain()
                .iter()
                .any(|command| matches!(command, Command::Code(CodeCommand::BringIn { .. }))),
            "it asks first at {at:?}"
        );
        desk.draw(cx, |window, cx| {
            let question = label(window, "code-bring-question-four");
            assert!(question.contains("src/photos.html"), "{at:?}: {question}");
            reveal(window, "code-cockpit", "code-bring-confirm-four", cx);
            window.click("code-bring-confirm-four", cx);
        });
        assert!(
            desk.drain().contains(&Command::Code(CodeCommand::BringIn {
                session_id: "four".into(),
                include: Vec::new(),
            })),
            "at {at:?}"
        );
        // Its work is in the project: that is the session dealt with.
        desk.deliver(
            CodeEvent::BroughtIn {
                session_id: "four".into(),
                into: "main".into(),
            },
            cx,
        );
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            let said = label(window, "code-cockpit-said");
            assert!(
                said.starts_with("Brought #4 Claude into the project."),
                "{at:?}: {said}"
            );
            see_seat(window, "one", cx);
            assert!(
                in_front(window, "one"),
                "the first that waits comes in front at {at:?}"
            );
        });
        // It is marked as looked at, so it does not come back among what waits
        // a moment later. Nothing else is sent.
        let sent: Vec<Command> = desk
            .drain()
            .into_iter()
            .filter(|command| {
                !matches!(
                    command,
                    Command::Code(
                        CodeCommand::Peek { .. }
                            | CodeCommand::GitRefresh { .. }
                            | CodeCommand::ListFolder { .. }
                            | CodeCommand::CheckEngines
                    )
                )
            })
            .collect();
        assert_eq!(
            sent,
            vec![Command::Code(CodeCommand::Seen {
                session_id: "four".into()
            })],
            "after the work went in at {at:?}"
        );
    }
}
