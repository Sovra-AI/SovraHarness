//! The focus band and the decision card as the chosen drawing has them: the
//! round previous and next, the place chip, a goal that ends inside its column,
//! the request said once as a chip beside the card's label, a question as tiles
//! in two columns, and the answers of a finished and of a working session.

use super::*;

/// Puts the session with this id in front from its seat.
fn show(desk: &Desk, id: &'static str, cx: &mut TestAppContext) {
    desk.draw(cx, |window, cx| {
        see_seat(window, id, cx);
        window.click(seat(id), cx);
        for _ in 0..3 {
            window.render_frame(cx);
        }
    });
    desk.drain();
}

fn same_row(a: gpui_kit::Bounds<gpui_kit::Pixels>, b: gpui_kit::Bounds<gpui_kit::Pixels>) -> bool {
    (a.center().y - b.center().y).abs() <= px(2.)
}

#[gpui_kit::test]
fn the_band_is_the_drawn_one_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (desk, _) = six(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, open_cockpit);
            desk.draw(cx, |window, cx| {
                let t = design::tokens(cx);
                let rem = window.rem_size();
                reveal(window, "code-cockpit", "code-cockpit-focus", cx);
                let page = window.find("code-cockpit").bounds();
                let band = window.find("code-cockpit-focus").bounds();
                assert!(
                    band.left() >= page.left() - px(1.) && band.right() <= page.right() + px(1.),
                    "the band is inside the page at {at:?}: {band:?} in {page:?}"
                );
                // The goal ends inside the band: it is cut with an ellipsis in its
                // own column and never runs past the pane's edge.
                let goal = window.find("code-cockpit-goal").bounds();
                assert!(
                    goal.left() >= band.left() - px(1.) && goal.right() <= band.right() + px(1.),
                    "the goal keeps inside the band at {at:?}: {goal:?} in {band:?}"
                );
                let line = rem * 0.84375 * 1.45;
                assert!(
                    goal.size.height <= line + px(2.),
                    "the goal is one line at {at:?}: {goal:?}"
                );
                // Previous, next and More are one set of round buttons.
                let side = t.cockpit.turn_button.to_pixels(rem);
                for id in [
                    "code-cockpit-previous",
                    "code-cockpit-next",
                    "code-cockpit-more",
                ] {
                    let button = window.find(id).bounds();
                    assert!(
                        (button.size.width - side).abs() <= px(1.)
                            && (button.size.height - side).abs() <= px(1.),
                        "{id} is the drawn round button at {at:?}: {button:?}"
                    );
                    assert!(
                        button.right() <= page.right() + px(1.),
                        "{id} is inside the page at {at:?}: {button:?}"
                    );
                }
                // The place chip is as high as the state pill beside it.
                let pill = t.cockpit.pill_height.to_pixels(rem);
                let place = window.find("code-cockpit-place").bounds();
                assert!(
                    (place.size.height - pill).abs() <= px(1.),
                    "the place chip is the drawn height at {at:?}: {place:?}"
                );
                let state = window.find("code-cockpit-pill").bounds();
                assert!(
                    (state.size.height - pill).abs() <= px(1.),
                    "the state pill is the drawn height at {at:?}: {state:?}"
                );
                if at.0 >= 1280. {
                    // Name, state and place are one row, in that order.
                    let who = window.find("code-cockpit-who").bounds();
                    assert!(
                        same_row(who, state) && same_row(state, place),
                        "one row at {at:?}: {who:?}, {state:?}, {place:?}"
                    );
                    assert!(
                        who.right() <= state.left() + px(1.)
                            && state.right() <= place.left() + px(1.),
                        "in the drawn order at {at:?}: {who:?}, {state:?}, {place:?}"
                    );
                }
            });
            none_sent(&desk, &format!("looking at the band at {at:?}"));
        }
    }
}

#[gpui_kit::test]
fn the_card_says_a_short_request_once_beside_its_label(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            let t = design::tokens(cx);
            let rem = window.rem_size();
            reveal(window, "code-cockpit", "code-cockpit-card", cx);
            let card = window.find("code-cockpit-card").bounds();
            let label = window.find("code-cockpit-card-label").bounds();
            let request = window.find("code-cockpit-request").bounds();
            assert!(
                window.try_find("code-cockpit-card-about").is_none(),
                "the request is not said a second time as a sentence at {at:?}"
            );
            assert!(
                request.left() >= card.left() && request.right() <= card.right() + px(1.),
                "the request is inside the card at {at:?}: {request:?} in {card:?}"
            );
            if at.0 >= 1280. {
                assert!(
                    same_row(label, request) && label.right() <= request.left(),
                    "the request is a chip beside the label at {at:?}: {label:?}, {request:?}"
                );
            }
            // The words start after the coloured edge and the card's own inset.
            let inset = (t.cockpit.edge + t.space.medium).to_pixels(rem);
            assert!(
                (label.left() - card.left() - inset).abs() <= px(1.5),
                "the label starts at the drawn inset at {at:?}: {label:?} in {card:?}"
            );
            // Every answer is a full-size button inside the card.
            let least = t.layout.control_height.to_pixels(rem);
            for id in [
                "code-cockpit-allow",
                "code-cockpit-always",
                "code-cockpit-instead",
                "code-cockpit-deny",
            ] {
                reveal(window, "code-cockpit", id, cx);
                let button = window.find(id).bounds();
                let card = window.find("code-cockpit-card").bounds();
                assert!(
                    button.size.height >= least - px(1.),
                    "{id} is a full-size button at {at:?}: {button:?}"
                );
                assert!(
                    button.left() >= card.left() - px(1.)
                        && button.right() <= card.right() + px(1.),
                    "{id} is inside the card at {at:?}: {button:?} in {card:?}"
                );
            }
        });
        none_sent(&desk, &format!("looking at the card at {at:?}"));
    }
}

#[gpui_kit::test]
fn a_question_is_tiles_in_two_columns_and_one_where_it_is_narrow(cx: &mut TestAppContext) {
    for at in SIZES {
        // Only this one waits, so it is the session in front.
        let (desk, _) = desk_and_shell(cx, at, &six_sessions());
        desk.starts("five", cx);
        desk.deliver(
            CodeEvent::Question {
                session_id: "five".into(),
                call_id: "q1".into(),
                questions: Some(vec![QuestionPrompt {
                    header: "Colour".into(),
                    question: "Which colour should the button be?".into(),
                    options: vec![
                        QuestionOption {
                            label: "Green".into(),
                            description: "Like the logo, which people already know".into(),
                        },
                        QuestionOption {
                            label: "Blue".into(),
                            description: "Like the links".into(),
                        },
                        QuestionOption {
                            label: "Grey".into(),
                            description: String::new(),
                        },
                    ],
                    multiple: false,
                }]),
            },
            cx,
        );
        desk.drain();
        desk.draw(cx, open_cockpit);
        desk.draw(cx, |window, cx| {
            assert_eq!(label(window, "code-cockpit-card-label"), "Asks");
            let mut tiles = Vec::new();
            for id in [
                "code-cockpit-choice-1",
                "code-cockpit-choice-2",
                "code-cockpit-choice-3",
            ] {
                reveal(window, "code-cockpit", id, cx);
                let tile = window.find(id).bounds();
                let card = window.find("code-cockpit-card").bounds();
                assert!(
                    tile.left() >= card.left() - px(1.) && tile.right() <= card.right() + px(1.),
                    "{id} is inside the card at {at:?}: {tile:?} in {card:?}"
                );
                tiles.push((tile.left(), tile.size.width));
            }
            if at.0 >= 1280. {
                let first = window.find("code-cockpit-choice-1").bounds();
                let second = window.find("code-cockpit-choice-2").bounds();
                let third = window.find("code-cockpit-choice-3").bounds();
                assert!(
                    same_row(first, second) && first.right() <= second.left(),
                    "two columns at {at:?}: {first:?}, {second:?}"
                );
                assert!(
                    (first.size.width - second.size.width).abs() <= px(1.),
                    "the columns are equal at {at:?}: {first:?}, {second:?}"
                );
                assert!(
                    third.top() >= first.bottom() && (third.left() - first.left()).abs() <= px(1.),
                    "the third starts a new row at {at:?}: {third:?} under {first:?}"
                );
            } else {
                // One column: every tile starts at the same edge, as wide as
                // the others.
                assert!(
                    tiles
                        .windows(2)
                        .all(|pair| (pair[0].0 - pair[1].0).abs() <= px(1.)
                            && (pair[0].1 - pair[1].1).abs() <= px(1.)),
                    "one column at {at:?}: {tiles:?}"
                );
            }
            // The two quiet ways on are the drawing's small buttons.
            let small = design::tokens(cx)
                .layout
                .compact_control_height
                .to_pixels(window.rem_size());
            for id in ["code-cockpit-own-answer", "code-cockpit-skip"] {
                reveal(window, "code-cockpit", id, cx);
                let button = window.find(id).bounds();
                assert!(
                    (button.size.height - small).abs() <= px(1.),
                    "{id} is the small button at {at:?}: {button:?}"
                );
            }
        });
        none_sent(&desk, &format!("looking at a question at {at:?}"));
    }
}

#[gpui_kit::test]
fn a_finished_copy_has_its_answers_in_one_row(cx: &mut TestAppContext) {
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
        show(&desk, "four", cx);
        desk.draw(cx, |window, cx| {
            assert_eq!(label(window, "code-cockpit-card-label"), "Finished");
            let mut row = Vec::new();
            for id in [
                "code-cockpit-save",
                "code-bring-in-open-four",
                "code-cockpit-leave",
            ] {
                reveal(window, "code-cockpit", id, cx);
                let button = window.find(id).bounds();
                let card = window.find("code-cockpit-card").bounds();
                assert!(
                    button.left() >= card.left() - px(1.)
                        && button.right() <= card.right() + px(1.),
                    "{id} is inside the card at {at:?}: {button:?} in {card:?}"
                );
                row.push(button);
            }
            assert_eq!(
                label(window, "code-bring-in-open-four"),
                "Bring the changes of Add a photo page into the project"
            );
            if at.0 >= 1280. {
                let row = [
                    "code-cockpit-save",
                    "code-bring-in-open-four",
                    "code-cockpit-leave",
                ]
                .map(|id| window.find(id).bounds());
                for pair in row.windows(2) {
                    assert!(
                        same_row(pair[0], pair[1]) && pair[0].right() <= pair[1].left() + px(1.),
                        "one row, in the drawn order, at {at:?}: {pair:?}"
                    );
                }
            }
        });
    }
}

#[gpui_kit::test]
fn a_working_session_has_the_drawn_stop_at_the_end_of_its_line(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        show(&desk, "six", cx);
        desk.draw(cx, |window, cx| {
            let t = design::tokens(cx);
            let rem = window.rem_size();
            assert_eq!(label(window, "code-cockpit-card-label"), "Working");
            reveal(window, "code-cockpit", "code-cockpit-stop", cx);
            let card = window.find("code-cockpit-card").bounds();
            let stop = window.find("code-cockpit-stop").bounds();
            let least = t.layout.control_height.to_pixels(rem);
            assert!(
                stop.size.height >= least - px(1.),
                "Stop is a full-size button at {at:?}: {stop:?}"
            );
            assert!(
                stop.left() >= card.left() && stop.right() <= card.right() + px(1.),
                "Stop is inside the card at {at:?}: {stop:?} in {card:?}"
            );
            if at.0 >= 1280. {
                let end = t.cockpit.card_pad_end.to_pixels(rem);
                assert!(
                    (card.right() - stop.right() - end).abs() <= px(2.),
                    "Stop stands at the far end at {at:?}: {stop:?} in {card:?}"
                );
                let label = window.find("code-cockpit-card-label").bounds();
                assert!(
                    same_row(label, stop),
                    "beside the line that says what it does at {at:?}: {label:?}, {stop:?}"
                );
            }
            assert!(
                label(window, "code-cockpit-working-note").starts_with("It does not need you."),
                "{at:?}"
            );
        });
    }
}
