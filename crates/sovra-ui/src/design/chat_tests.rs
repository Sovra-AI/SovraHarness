//! Each chat piece is drawn at its drawn size, follows the text size, stays in
//! its pane and says what it is to a screen reader, in both themes.

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, Hsla, Render, Rgba, TestAppContext, px, size};
use sovra_core::models::InterfaceScale;
use sovra_runtime::Client;

use super::super::{avatar, quiet_icon_button, send_button_pressable, set_interface_scale};
use super::*;

const LONG: &str = "The checkout form now checks the card number, the date and the three \
    digits as they are typed, and says what is wrong under each field. I ran the tests and \
    they pass. Two of them were out of date, so I brought them up to what the form does now, \
    and I left the old wording of the postcode message as it was, since you asked for that.";

/// Every piece the tests look for, whatever the window.
const PIECES: [&str; 27] = [
    "frame",
    "reply",
    "mark",
    "cap",
    "prose",
    "logo",
    "ring",
    "cap-long",
    "emoji",
    "cap-compact",
    "bubble",
    "cap-you",
    "copy",
    "bubble-wait",
    "bubble-beside",
    "again",
    "fold",
    "fold-open",
    "event",
    "compact",
    "ask",
    "choice",
    "pill",
    "chip",
    "send",
    "pill-tall",
    "menu",
];

/// One of every piece, in the frame of a conversation.
struct Kit;

impl Render for Kit {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let reply = reply_row(
            avatar("mark", Some("claude"), AvatarSize::Reply),
            caption(
                "cap",
                "Claude · Opus",
                "checkout-validation · 2 min ago",
                cx,
            ),
            chat_prose(cx).id("prose").test_support().child(LONG),
            cx,
        )
        .id("reply")
        .test_support();
        let sovra = reply_row(
            logo_mark("logo", AvatarSize::Reply, Some("ring".into()), cx),
            caption("cap-long", "Sovra · a model with a long name", LONG, cx),
            v_flex()
                .child("Done.")
                .child(action_row(cx).child(quiet_icon_button(
                    "save",
                    IconName::Copy,
                    "Copy the reply",
                    cx,
                ))),
            cx,
        );
        let compact = reply_row_compact(
            emoji_mark("emoji", "🦊", AvatarSize::Line, "Fox", cx),
            caption("cap-compact", "Fox · Researcher", "", cx),
            "Here is what I found.",
            cx,
        );
        let yours = own_bubble("bubble", LONG)
            .caption(caption("cap-you", "", "You to #1 checkout · 2 min ago", cx))
            .under(action_row(cx).justify_end().child(quiet_icon_button(
                "copy",
                IconName::Copy,
                "Copy",
                cx,
            )));
        let waiting = own_bubble("bubble-wait", "And then run the tests")
            .caption(caption("cap-wait", "", "Waiting to be sent", cx))
            .waiting(true);
        let beside = own_bubble("bubble-beside", "Try that again")
            .beside(quiet_icon_button("again", IconName::Copy, "Send again", cx))
            .share(0.85);
        let folded = steps_rail(
            [steps_header(
                "fold",
                false,
                "Took 11 steps",
                Some("last: Ran npm test".into()),
                None,
                cx,
            )],
            cx,
        );
        let opened = steps_rail(
            [
                steps_header(
                    "fold-open",
                    true,
                    "Took 2 steps",
                    Some("last: Ran npm test".into()),
                    Some(
                        round_mark(RoundMark::Problem, t.layout.badge_size, cx).into_any_element(),
                    ),
                    cx,
                )
                .into_any_element(),
                step_row(Some("Read".into()), "src/checkout/form.ts", None, false, cx)
                    .into_any_element(),
                step_row(
                    Some("Ran".into()),
                    "npm test",
                    Some("failed".into()),
                    true,
                    cx,
                )
                .id("step-bad")
                .test_support()
                .into_any_element(),
            ],
            cx,
        );
        let event = event_row("event", RoundMark::Done, "Saved changes · 3 files", cx)
            .role(Role::Note)
            .aria_label("Saved changes · 3 files");
        let other = compact_row(
            "compact",
            avatar("compact-mark", Some("codex"), AvatarSize::Line),
            "#2 Codex",
            LONG,
            Some("1 min".into()),
            cx,
        )
        .accessibility_label("#2 Codex. Show it");
        let ask = ask_card("ask", Standing::Needs, cx)
            .role(Role::Group)
            .aria_label("Claude asks which to keep")
            .child(ask_label("Asks", Standing::Needs, cx))
            .child(LONG)
            .child(ask_why("It cannot tell which of the two you meant.", cx))
            .child(choice_row(
                "choice",
                "Keep both",
                Some("Nothing is thrown away".into()),
                cx,
            ));
        let pill = |id: &'static str, place: &'static str, tall: bool| {
            let words = div().when(tall, |words| words.h(t.cockpit.talk_floor));
            message_pill_growing(id, false, cx)
                .child(pill_chip_slot(
                    message_chip_button(
                        format!("chip{place}"),
                        ChipKind::To,
                        Some("To"),
                        "Sovra",
                        false,
                        cx,
                    ),
                    cx,
                ))
                .child(pill_field(words.child("Write a message"), cx))
                .child(pill_slot(
                    send_button_pressable(format!("send{place}"), false, cx)
                        .accessibility_label("Send"),
                    cx,
                ))
        };
        let menu = menu_panel("menu", cx).child(
            menu_panel_row("menu-row", cx)
                .accessibility_label("Plan first")
                .child("Plan first"),
        );
        chat_gutters(cx).py(t.space.small).child(
            chat_frame(cx)
                .id("frame")
                .test_support()
                .flex()
                .flex_col()
                .child(reply)
                .child(sovra)
                .child(compact)
                .child(yours)
                .child(waiting)
                .child(beside)
                .child(folded)
                .child(opened)
                .child(event)
                .child(other)
                .child(ask)
                .child(pill("pill", "", false))
                .child(pill("pill-tall", "-tall", true))
                .child(menu),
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

/// The kit in a window of each of these sizes, at each text size and in both themes.
fn each_size(
    cx: &mut TestAppContext,
    sizes: &[(f32, f32)],
    mut check: impl FnMut(&mut Window, &mut App, u16, ThemeMode),
) {
    let (client, _, _) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    for &(width, height) in sizes {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for percent in [100, 200] {
                cx.update(|cx| {
                    Theme::change(mode, None, cx);
                    set_interface_scale(InterfaceScale::from_percent(percent), cx);
                });
                let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                    let view = cx.new(|_| Kit);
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
}

/// `reference` pixels of the drawing at the text size that shows.
fn drawn(reference: f32, window: &Window) -> Pixels {
    window.rem_size() * (reference / 16.)
}

fn close(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() < px(1.1)
}

/// A pixel of rounding.
const SLACK: Pixels = px(1.1);

#[gpui_kit::test]
fn the_frame_is_860_and_centred_and_prose_keeps_its_measure(cx: &mut TestAppContext) {
    each_size(cx, &[(1280., 3200.)], |window, _, percent, _| {
        let pane = window.viewport_size().width;
        let frame = window.find("frame").bounds();
        let room = pane - drawn(28., window) * 2.;
        let wide = drawn(860., window).min(room);
        assert!(
            close(frame.size.width, wide),
            "at {percent}%: {frame:?} for {wide:?}"
        );
        assert!(
            close(frame.left(), pane - frame.right()),
            "at {percent}%: {frame:?} in {pane:?}"
        );
        let prose = window.find("prose").bounds();
        assert!(
            prose.size.width <= drawn(736., window) + SLACK && prose.right() <= frame.right(),
            "at {percent}%: {prose:?}"
        );
        if percent == 100 {
            assert!(close(prose.size.width, drawn(736., window)), "{prose:?}");
        }
    });
}

#[gpui_kit::test]
fn a_reply_has_its_round_mark_beside_its_first_line_under_a_one_line_caption(
    cx: &mut TestAppContext,
) {
    each_size(cx, &[(1280., 3200.)], |window, _, percent, _| {
        let frame = window.find("frame").bounds();
        let mark = window.find("mark");
        let side = drawn(28., window);
        let round = mark.bounds();
        assert!(
            close(round.size.width, side) && close(round.size.height, side),
            "at {percent}%: {round:?}"
        );
        assert_eq!(mark.label(), Some("Claude"));
        let cap = window.find("cap");
        assert_eq!(
            cap.label(),
            Some("Claude · Opus · checkout-validation · 2 min ago")
        );
        assert_eq!(cap.role(), Some(Role::Caption));
        // The mark stands under the caption's line, and the words start 40 in.
        assert!(
            close(round.top() - cap.bounds().top(), drawn(16., window)),
            "at {percent}%: {round:?} under {:?}",
            cap.bounds()
        );
        let prose = window.find("prose").bounds();
        assert!(
            close(prose.left() - round.left(), drawn(40., window)),
            "at {percent}%: {prose:?} after {round:?}"
        );
        assert!(prose.top() >= cap.bounds().bottom());
        // A caption too long for its line is cut, not wrapped.
        let long = window.find("cap-long").bounds();
        assert!(
            long.size.height <= drawn(18., window) && long.right() <= frame.right() + SLACK,
            "at {percent}%: {long:?} in {frame:?}"
        );
        // Sovra's own mark is the logo, with a ring while it writes.
        assert_eq!(window.find("logo").label(), Some("Sovra logo"));
        let ring = window.find("ring").bounds();
        assert!(
            close(ring.size.width, side) && close(ring.size.height, side),
            "at {percent}%: {ring:?}"
        );
        // A helper's emoji stands in the caption's line in a narrow pane.
        let emoji = window.find("emoji");
        assert_eq!(emoji.label(), Some("Fox"));
        assert!(close(emoji.bounds().size.width, drawn(20., window)));
        let beside = window.find("cap-compact").bounds();
        assert!(beside.left() >= emoji.bounds().right() && beside.top() < emoji.bounds().bottom());
    });
}

#[gpui_kit::test]
fn the_persons_bubble_is_at_the_far_side_and_no_wider_than_560(cx: &mut TestAppContext) {
    each_size(cx, &[(1280., 3200.)], |window, _, percent, _| {
        let frame = window.find("frame").bounds();
        let bubble = window.find("bubble").bounds();
        let most = drawn(560., window).min(frame.size.width);
        assert!(
            bubble.size.width <= most + SLACK && close(bubble.right(), frame.right()),
            "at {percent}%: {bubble:?} in {frame:?}"
        );
        // The long message wraps: it is taller than two lines.
        assert!(
            bubble.size.height > drawn(60., window),
            "at {percent}%: {bubble:?}"
        );
        let cap = window.find("cap-you");
        assert_eq!(cap.label(), Some("You to #1 checkout · 2 min ago"));
        assert!(
            cap.bounds().bottom() <= bubble.top() + SLACK
                && close(cap.bounds().right(), frame.right()),
            "at {percent}%: {:?} over {bubble:?}",
            cap.bounds()
        );
        let copy = window.find("copy");
        assert_eq!(copy.label(), Some("Copy"));
        assert!(
            copy.bounds().top() >= bubble.bottom() - SLACK
                && copy.bounds().right() <= frame.right() + SLACK,
            "at {percent}%: {:?} under {bubble:?}",
            copy.bounds()
        );
        // One that waits is the same shape at the same side.
        let waits = window.find("bubble-wait").bounds();
        assert!(
            close(waits.right(), frame.right()),
            "at {percent}%: {waits:?}"
        );
        // Buttons beside a bubble stand before it, level with its last line.
        let beside = window.find("bubble-beside").bounds();
        let again = window.find("again").bounds();
        assert!(
            again.right() <= beside.left() + SLACK
                && close(again.bottom(), beside.bottom())
                && close(beside.right(), frame.right()),
            "at {percent}%: {again:?} before {beside:?}"
        );
    });
}

#[gpui_kit::test]
fn steps_fold_to_one_line_on_a_rail_at_the_text_edge(cx: &mut TestAppContext) {
    each_size(cx, &[(1280., 3200.)], |window, _, percent, _| {
        let edge = window.find("mark").bounds().left() + drawn(40., window);
        let fold = window.find("fold");
        assert_eq!(
            fold.label(),
            Some("Took 11 steps · last: Ran npm test. Show the steps")
        );
        let line = fold.bounds();
        assert!(
            line.size.height >= drawn(26., window) - SLACK && line.left() >= edge - SLACK,
            "at {percent}%: {line:?} from {edge:?}"
        );
        let open = window.find("fold-open");
        assert_eq!(
            open.label(),
            Some("Took 2 steps · last: Ran npm test. Hide the steps")
        );
        let step = window.find("step-bad").bounds();
        assert!(
            step.top() >= open.bounds().bottom() - SLACK && step.left() >= edge - SLACK,
            "at {percent}%: {step:?}"
        );
        let event = window.find("event");
        assert_eq!(event.label(), Some("Saved changes · 3 files"));
        assert!(
            event.bounds().size.height >= drawn(24., window) - SLACK,
            "at {percent}%: {:?}",
            event.bounds()
        );
        let other = window.find("compact");
        assert_eq!(other.label(), Some("#2 Codex. Show it"));
        assert!(
            other.bounds().size.height >= drawn(28., window) - SLACK,
            "at {percent}%: {:?}",
            other.bounds()
        );
    });
}

#[gpui_kit::test]
fn a_card_that_asks_keeps_its_answers_inside_and_says_them(cx: &mut TestAppContext) {
    each_size(cx, &[(1280., 3200.)], |window, _, percent, _| {
        let ask = window.find("ask");
        assert_eq!(ask.label(), Some("Claude asks which to keep"));
        assert_eq!(ask.role(), Some(Role::Group));
        let card = ask.bounds();
        let choice = window.find("choice");
        assert_eq!(choice.label(), Some("Keep both. Nothing is thrown away"));
        let answer = choice.bounds();
        assert!(
            answer.left() >= card.left()
                && answer.right() <= card.right()
                && answer.bottom() <= card.bottom(),
            "at {percent}%: {answer:?} in {card:?}"
        );
        let menu = window.find("menu").bounds();
        assert!(
            menu.size.width <= drawn(380., window) + SLACK,
            "at {percent}%: {menu:?}"
        );
        let row = window.find("menu-row");
        assert_eq!(row.label(), Some("Plan first"));
        assert!(
            row.bounds().size.height >= drawn(36., window) - SLACK
                && row.bounds().right() <= menu.right(),
            "at {percent}%: {:?} in {menu:?}",
            row.bounds()
        );
    });
}

#[gpui_kit::test]
fn the_message_pill_is_52_with_one_line_and_keeps_its_arrow_on_the_last(cx: &mut TestAppContext) {
    each_size(cx, &[(1280., 3200.)], |window, _, percent, _| {
        let pill = window.find("pill").bounds();
        assert!(
            close(pill.size.height, drawn(52., window)),
            "at {percent}%: {pill:?}"
        );
        let chip = window.find("chip");
        assert_eq!(chip.label(), Some("To Sovra"));
        let send = window.find("send");
        assert_eq!(send.label(), Some("Send"));
        let (chip, send) = (chip.bounds(), send.bounds());
        assert!(
            close(chip.size.height, drawn(32., window))
                && close(send.size.width, drawn(36., window))
                && close(send.size.height, drawn(36., window)),
            "at {percent}%: {chip:?} {send:?}"
        );
        assert!(
            chip.left() >= pill.left()
                && chip.right() < send.left()
                && send.right() <= pill.right(),
            "at {percent}%: {chip:?} {send:?} in {pill:?}"
        );
        // With one line the chip stands at the middle of the arrow.
        assert!(
            close(chip.center().y, send.center().y),
            "at {percent}%: {chip:?} {send:?}"
        );
        // A tall draft keeps the chip and the arrow on its last line.
        let tall = window.find("pill-tall").bounds();
        let (chip, send) = (
            window.find("chip-tall").bounds(),
            window.find("send-tall").bounds(),
        );
        assert!(
            tall.size.height > drawn(96., window),
            "at {percent}%: {tall:?}"
        );
        let foot = tall.bottom() - send.bottom();
        assert!(
            foot >= drawn(7., window) - SLACK && foot <= drawn(7., window) + SLACK * 2.,
            "at {percent}%: {send:?} in {tall:?}"
        );
        assert!(
            close(chip.center().y, send.center().y),
            "at {percent}%: {chip:?} {send:?}"
        );
    });
}

#[gpui_kit::test]
fn nothing_leaves_a_small_pane_or_spreads_over_a_wide_one(cx: &mut TestAppContext) {
    each_size(
        cx,
        &[(640., 420.), (2560., 1200.)],
        |window, _, percent, _| {
            let pane = window.viewport_size().width;
            let frame = window.find("frame").bounds();
            assert!(
                frame.size.width <= drawn(860., window) + SLACK
                    && close(frame.left(), pane - frame.right()),
                "{pane:?} at {percent}%: {frame:?}"
            );
            for piece in PIECES {
                let bounds = window.find(piece).bounds();
                assert!(
                    bounds.left() >= frame.left() - SLACK
                        && bounds.right() <= frame.right() + SLACK,
                    "{pane:?} at {percent}%: {piece} {bounds:?} in {frame:?}"
                );
            }
            let bubble = window.find("bubble").bounds();
            assert!(
                bubble.size.width <= drawn(560., window).min(frame.size.width) + SLACK,
                "{pane:?} at {percent}%: {bubble:?}"
            );
        },
    );
}

#[gpui_kit::test]
fn the_quiet_words_of_a_chat_are_readable_in_both_themes(cx: &mut TestAppContext) {
    let (client, _, _) = Client::loopback();
    cx.update(|cx| {
        crate::init(client, cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, None, cx);
            let t = tokens(cx);
            let theme = cx.theme();
            // A caption's quiet words and its name, and the words of a step.
            for ink in [theme.muted_foreground, t.text_secondary] {
                let read = contrast(ink, t.canvas, t.canvas);
                assert!(read >= 4.5, "{mode:?} words: {read}");
            }
            // The arrow before there are words, on the plain button ground.
            let idle = contrast(t.chat.send_idle_foreground, theme.button, t.canvas);
            assert!(idle >= 3., "{mode:?} idle arrow: {idle}");
            // The dashed edge of a message that waits.
            let edge = contrast(t.cockpit.control_edge, t.canvas, t.canvas);
            assert!(edge >= 3., "{mode:?} dashed edge: {edge}");
            // The label of a card in each state's ink, on the card's ground.
            for standing in [
                Standing::Needs,
                Standing::Stuck,
                Standing::Ready,
                Standing::Working,
            ] {
                let read = contrast(standing.tone(cx).ink, t.matte, t.matte);
                assert!(read >= 4.5, "{mode:?} {standing:?} label: {read}");
            }
        }
    });
}

#[gpui_kit::test]
fn the_chat_measures_are_the_drawings_and_the_tail_mirrors(cx: &mut TestAppContext) {
    let (client, _, _) = Client::loopback();
    cx.update(|cx| {
        crate::init(client, cx);
        let m = chat_measures(cx);
        for (token, reference) in [
            (m.frame, 860.),
            (m.gutter, 28.),
            (m.prose, 736.),
            (m.bubble, 560.),
            (m.indent, 40.),
            (m.row_gap, 5.),
        ] {
            assert!((token.0 * 16. - reference).abs() < 0.01, "{reference}");
        }
        let chat = &tokens(cx).chat;
        let (round, tail) = (chat.user_bubble_radius, chat.user_bubble_tail_radius);
        assert_eq!(bubble_corners(false, cx), [round, round, tail, round]);
        assert_eq!(bubble_corners(true, cx), [round, round, round, tail]);
        assert_eq!(caption_words("Claude", "").to_string(), "Claude");
        assert_eq!(caption_words("", "You · now").to_string(), "You · now");
        assert_eq!(caption_words("Claude", "now").to_string(), "Claude · now");
    });
}
