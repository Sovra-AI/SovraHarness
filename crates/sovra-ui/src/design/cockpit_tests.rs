//! Each Cockpit piece is drawn at its drawn size, follows the text size and says
//! what it is to a screen reader, in both themes.

use gpui_kit::component::{Root, Theme, ThemeMode, v_flex};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, Render, Rgba, TestAppContext};
use sovra_core::models::InterfaceScale;
use sovra_runtime::Client;

use super::*;

const SIZES: [(AvatarSize, &str, f32); 5] = [
    (AvatarSize::Line, "line", 20.),
    (AvatarSize::Reply, "reply", 28.),
    (AvatarSize::Seat, "seat", 34.),
    (AvatarSize::Calm, "calm", 40.),
    (AvatarSize::Front, "front", 52.),
];

const PROGRAMS: [(Option<&str>, &str); 7] = [
    (None, "Sovra"),
    (Some("claude"), "Claude"),
    (Some("codex"), "Codex"),
    (Some("grok"), "Grok"),
    (Some("opencode"), "OpenCode"),
    (Some("antigravity"), "Antigravity"),
    (Some("aider"), "aider"),
];

const LINES: [(LineKind, &str); 4] = [
    (LineKind::Held, "held"),
    (LineKind::Done, "done"),
    (LineKind::About(Standing::Ready), "about"),
    (LineKind::Problem, "problem"),
];

/// One of every piece, in a column as wide as the window.
struct Pieces;

impl Render for Pieces {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let marks = SIZES.into_iter().flat_map(|(size, place, _)| {
            Standing::ALL.into_iter().map(move |standing| {
                avatar(
                    format!("mark-{place}-{}", standing.word()),
                    Some("claude"),
                    size,
                )
                .standing(standing)
                .turning(true)
            })
        });
        let letters = PROGRAMS
            .into_iter()
            .map(|(engine, name)| avatar(format!("letters-{name}"), engine, AvatarSize::Reply));
        let pills = Standing::ALL.into_iter().map(|standing| {
            tone_pill(
                format!("pill-{}", standing.word()),
                standing,
                "Needs you · waiting 4 min",
                None,
                cx,
            )
        });
        let keys = [
            ("A", KeyOn::Primary),
            ("D", KeyOn::Button),
            ("Shift+A", KeyOn::Button),
            ("9", KeyOn::Bar),
        ]
        .map(|(key, on)| {
            div()
                .id(format!("key-{key}"))
                .test_support()
                .child(key_cap(key, on, cx))
        });
        let boxes = [
            (
                "to",
                ChipKind::To,
                Some("To"),
                "#1 checkout-validation",
                true,
            ),
            ("new", ChipKind::New, None, "New session", false),
            (
                "answer",
                ChipKind::Answer,
                Some("Answer for"),
                "#2 Codex",
                false,
            ),
            (
                "problem",
                ChipKind::Problem,
                None,
                "No session is called a-very-long-name-that-cannot-fit-in-the-chip",
                false,
            ),
        ]
        .map(|(place, kind, lead, name, ready)| {
            message_pill(format!("box-{place}"), ready, cx)
                .child(message_chip(format!("chip-{place}"), kind, lead, name, cx))
                .child(div().flex_1().min_w_0().child("Reply to #1 Claude"))
                .child(
                    send_button(format!("send-{place}"), ready, cx)
                        .accessibility_label("Send this message to the session (Enter)"),
                )
        });
        let lines = LINES.map(|(kind, place)| {
            status_line(
                format!("line-{place}"),
                kind,
                "Allow once for #1 Claude",
                " · sends in 5 s. Now showing #2 Codex.",
                cx,
            )
            .child(
                super::super::button(format!("line-{place}-cancel"), "Cancel", cx)
                    .flex_shrink_0()
                    .child(key_cap("Z", KeyOn::Button, cx)),
            )
            .child(round_fill_button(
                format!("line-{place}-dismiss"),
                IconName::Close,
                t.cockpit.dismiss,
                "Dismiss",
                cx,
            ))
        });
        v_flex()
            .size_full()
            .items_start()
            .gap(t.space.small)
            .p(t.space.small)
            .child(h_flex().flex_wrap().gap(t.space.small).children(marks))
            .child(h_flex().flex_wrap().gap(t.space.small).children(letters))
            .child(h_flex().flex_wrap().gap(t.space.small).children(pills))
            .child(tone_pill(
                "pill-all-clear",
                Standing::Ready,
                "All clear",
                None,
                cx,
            ))
            .child(tone_pill_button(
                "count-stuck",
                Standing::Stuck,
                "Stuck",
                Some(1),
                cx,
            ))
            .child(h_flex().gap(t.space.small).children(keys))
            .children(boxes)
            .children(lines)
            .child(
                div()
                    .id("lone-line")
                    .test_support()
                    .w_full()
                    .child(status_line("line-lone", LineKind::Done, "Sent.", "", cx)),
            )
    }
}

fn contrast(ink: Hsla, ground: Hsla, under: Hsla) -> f32 {
    let luminance = |shade: Hsla| {
        let shade = Rgba::from(shade);
        let linear = |v: f32| {
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(shade.r) + 0.7152 * linear(shade.g) + 0.0722 * linear(shade.b)
    };
    // A ground that is a veil is read together with what is under it.
    let (ink, ground) = (luminance(ink), luminance(under.blend(ground)));
    (ink.max(ground) + 0.05) / (ink.min(ground) + 0.05)
}

/// The window is tall enough for every piece at twice the text size.
fn each_size(
    cx: &mut TestAppContext,
    mut check: impl FnMut(&mut Window, &mut App, u16, ThemeMode),
) {
    let (client, _, _) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for percent in [100, 200] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                super::super::set_interface_scale(InterfaceScale::from_percent(percent), cx);
            });
            let window = cx.open_window(size(px(1280.), px(2400.)), |window, cx| {
                let view = cx.new(|_| Pieces);
                Root::new(view, window, cx)
            });
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                check(window, cx, percent, mode);
            })
            .expect("the window is open");
        }
    }
}

/// `reference` pixels of the drawing at the text size that shows.
fn drawn(reference: f32, window: &Window) -> Pixels {
    window.rem_size() * (reference / 16.)
}

fn close(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() < px(0.6)
}

#[gpui_kit::test]
fn a_program_mark_is_its_drawn_size_and_says_who_and_how(cx: &mut TestAppContext) {
    each_size(cx, |window, _, percent, _| {
        for (_, place, reference) in SIZES {
            for standing in Standing::ALL {
                let mark = window.find(format!("mark-{place}-{}", standing.word()));
                let bounds = mark.bounds().size;
                let side = drawn(reference, window);
                assert!(
                    close(bounds.width, side) && close(bounds.height, side),
                    "{place} {standing:?} at {percent}%: {bounds:?}"
                );
                assert_eq!(
                    mark.label(),
                    Some(format!("Claude, {}", standing.word()).as_str())
                );
                assert_eq!(mark.role(), Some(Role::Image));
            }
        }
        // Without a state it is the letters alone, named by the program. One
        // Sovra does not know keeps the name it came with.
        for (_, name) in PROGRAMS {
            let letters = window.find(format!("letters-{name}"));
            assert_eq!(letters.label(), Some(name));
            assert!(close(letters.bounds().size.width, drawn(28., window)));
        }
    });
}

#[gpui_kit::test]
fn every_program_has_letters_on_a_tile_of_its_own(cx: &mut TestAppContext) {
    let (client, _, _) = Client::loopback();
    cx.update(|cx| {
        crate::init(client, cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, None, cx);
            let t = tokens(cx);
            let mut tiles: Vec<_> = PROGRAMS[..6]
                .iter()
                .map(|(engine, _)| program_tone(*engine, cx))
                .collect();
            for tile in &tiles {
                let read = contrast(tile.foreground, tile.background, t.canvas);
                assert!(read >= 4.5, "{mode:?}: {read}");
            }
            tiles.dedup_by(|a, b| a.background == b.background);
            assert_eq!(tiles.len(), 6, "{mode:?}: two programs share a tile");
            // A program without a tone of its own stands on the neutral one.
            assert_eq!(
                program_tone(Some("aider"), cx).background,
                t.tiles.neutral.background
            );
        }
    });
}

#[gpui_kit::test]
fn a_tone_pill_is_24_high_and_reads_its_words_and_count(cx: &mut TestAppContext) {
    each_size(cx, |window, _, percent, _| {
        for standing in Standing::ALL {
            let pill = window.find(format!("pill-{}", standing.word()));
            assert!(
                close(pill.bounds().size.height, drawn(24., window)),
                "{standing:?} at {percent}%: {:?}",
                pill.bounds()
            );
            assert_eq!(pill.label(), Some("Needs you · waiting 4 min"));
            assert_eq!(pill.role(), Some(Role::Status));
        }
        assert_eq!(window.find("pill-all-clear").label(), Some("All clear"));
        let count = window.find("count-stuck");
        assert_eq!(count.label(), Some("Stuck 1"));
        assert!(
            close(count.bounds().size.height, drawn(24., window)),
            "at {percent}%: {:?}",
            count.bounds()
        );
    });
}

#[gpui_kit::test]
fn state_tones_are_readable_in_both_themes(cx: &mut TestAppContext) {
    let (client, _, _) = Client::loopback();
    cx.update(|cx| {
        crate::init(client, cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, None, cx);
            let t = tokens(cx);
            for standing in Standing::ALL {
                let tone = standing.tone(cx);
                // The words of a pill on its ground, on each ground of the page.
                for under in [t.canvas, t.chrome, t.subtle, t.matte] {
                    let read = contrast(tone.ink, tone.ground, under);
                    assert!(read >= 4.5, "{mode:?} {standing:?} words: {read}");
                }
                // The ring, the edge and the badge are seen against the page.
                for under in [t.canvas, t.chrome] {
                    let seen = contrast(tone.line, under, under);
                    assert!(seen >= 3., "{mode:?} {standing:?} line: {seen}");
                }
            }
            // The sign in a solid badge, for the three states that have one.
            for standing in [Standing::Needs, Standing::Stuck, Standing::Ready] {
                let line = standing.tone(cx).line;
                let seen = contrast(t.cockpit.badge_ink, line, line);
                assert!(seen >= 3., "{mode:?} {standing:?} badge: {seen}");
            }
        }
    });
}

#[test]
fn the_states_map_from_what_a_session_waits_for() {
    let of = Standing::of;
    assert_eq!(of(Some(Need::Request), AgentState::Stuck), Standing::Needs);
    assert_eq!(of(Some(Need::Stuck), AgentState::Stuck), Standing::Stuck);
    assert_eq!(
        of(Some(Need::CheckFailing), AgentState::Working),
        Standing::Stuck
    );
    assert_eq!(of(Some(Need::Ready), AgentState::Finished), Standing::Ready);
    assert_eq!(of(None, AgentState::Working), Standing::Working);
    // Answered here a moment ago: it does not wait, whatever the board says.
    for state in [
        AgentState::NeedsYou,
        AgentState::Stuck,
        AgentState::Finished,
        AgentState::Quiet,
    ] {
        assert_eq!(of(None, state), Standing::Idle);
    }
}

#[gpui_kit::test]
fn a_key_cap_is_17_high_and_at_least_as_wide(cx: &mut TestAppContext) {
    each_size(cx, |window, _, percent, _| {
        let side = drawn(17., window);
        for key in ["A", "D", "9"] {
            let cap = window.find(format!("key-{key}")).bounds().size;
            assert!(
                close(cap.height, side) && close(cap.width, side),
                "{key} at {percent}%: {cap:?}"
            );
        }
        let long = window.find("key-Shift+A").bounds().size;
        assert!(
            close(long.height, side) && long.width > side * 2.,
            "{long:?}"
        );
    });
}

#[gpui_kit::test]
fn the_message_pill_holds_its_chip_its_words_and_a_round_send(cx: &mut TestAppContext) {
    each_size(cx, |window, _, percent, _| {
        for place in ["to", "new", "answer", "problem"] {
            let pill = window.find(format!("box-{place}")).bounds();
            let chip = window.find(format!("chip-{place}"));
            let send = window.find(format!("send-{place}"));
            assert!(
                close(pill.size.height, drawn(52., window)),
                "{place} at {percent}%: {pill:?}"
            );
            assert!(close(chip.bounds().size.height, drawn(32., window)));
            assert!(chip.bounds().size.width <= drawn(300., window) + px(0.6));
            let round = send.bounds();
            assert!(
                close(round.size.width, drawn(36., window))
                    && close(round.size.height, drawn(36., window)),
                "{place} at {percent}%: {round:?}"
            );
            // The chip is the first thing in the pill and the arrow the last.
            assert!(chip.bounds().left() >= pill.left() && chip.bounds().right() < round.left());
            assert!(round.right() <= pill.right() && round.top() >= pill.top());
            assert_eq!(
                send.label(),
                Some("Send this message to the session (Enter)")
            );
        }
        assert_eq!(
            window.find("chip-to").label(),
            Some("To #1 checkout-validation")
        );
        assert_eq!(window.find("chip-new").label(), Some("New session"));
        assert_eq!(
            window.find("chip-answer").label(),
            Some("Answer for #2 Codex")
        );
    });
}

#[gpui_kit::test]
fn a_status_line_reads_as_one_sentence_and_keeps_its_buttons_inside(cx: &mut TestAppContext) {
    each_size(cx, |window, _, percent, _| {
        for (_, place) in LINES {
            let line = window.find(format!("line-{place}"));
            assert_eq!(
                line.label(),
                Some("Allow once for #1 Claude · sends in 5 s. Now showing #2 Codex.")
            );
            assert_eq!(line.role(), Some(Role::Status));
            let bounds = line.bounds();
            let cancel = window.find(format!("line-{place}-cancel")).bounds();
            let dismiss = window.find(format!("line-{place}-dismiss"));
            assert_eq!(dismiss.label(), Some("Dismiss"));
            let away = dismiss.bounds();
            assert!(
                close(away.size.width, drawn(26., window)),
                "{place} at {percent}%: {away:?}"
            );
            assert!(
                cancel.right() <= away.left() && away.right() <= bounds.right(),
                "{place} at {percent}%: {cancel:?} {away:?} in {bounds:?}"
            );
            assert!(cancel.top() >= bounds.top() && cancel.bottom() <= bounds.bottom());
        }
        // A line with nothing after its first words says only those.
        assert_eq!(window.find("line-lone").label(), Some("Sent."));
        let lone = window.find("line-lone").bounds();
        assert!(close(
            lone.size.width,
            window.find("lone-line").bounds().size.width
        ));
    });
}

#[gpui_kit::test]
fn the_cockpit_scale_is_the_drawings(cx: &mut TestAppContext) {
    let (client, _, _) = Client::loopback();
    cx.update(|cx| {
        crate::init(client, cx);
        let c = tokens(cx).cockpit;
        let px16 = |rems: Rems| rems.0 * 16.;
        for (token, reference) in [
            (c.column_width, 860.),
            (c.gutter, 28.),
            (c.rail_width, 392.),
            (c.ring, 34.),
            (c.ring_calm, 40.),
            (c.ring_front, 52.),
            (c.avatar_small, 20.),
            (c.pill_height, 24.),
            (c.chip_height, 32.),
            (c.box_min_height, 52.),
            (c.key_cap, 17.),
            (c.title_height, 40.),
            (c.presence_height, 82.),
        ] {
            assert!((px16(token) - reference).abs() < 0.01, "{reference}");
        }
        assert!((px16(tokens(cx).chat.avatar) - 28.).abs() < 0.01);
        assert!((px16(tokens(cx).chat.send_size) - 36.).abs() < 0.01);
        // To each side of the words in the message pill's chip.
        assert!((px16(tokens(cx).chat.message_padding) - 11.).abs() < 0.01);
    });
}
