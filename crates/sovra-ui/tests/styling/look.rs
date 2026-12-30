//! Nothing has an outline, so tones and inks have to do that work: on every surface and
//! in both themes.

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{Hsla, TestAppContext};
use sovra_runtime::Client;
use sovra_ui::design;

#[gpui_kit::test]
fn what_sovra_says_can_be_read_in_both_themes(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, None, cx);
            let t = design::tokens(cx);
            assert!(super::contrast(t.speech_foreground, t.speech) >= 4.5);
            assert!(
                super::contrast(cx.theme().ring, t.speech) >= 3.0,
                "{mode:?}: the keyboard's ring shows on the bubble"
            );
            // Words that say something went wrong or well stand on every surface.
            for ground in [t.canvas, t.matte, t.subtle, t.chrome] {
                for ink in [cx.theme().danger, cx.theme().success, cx.theme().warning] {
                    let ratio = super::contrast(ink, ground);
                    assert!(ratio >= 4.5, "{mode:?}: {ink:?} on {ground:?} is {ratio}");
                }
            }
        }
    });
}

/// How far two colours are apart in the channel that differs most, from 0 to 1.
fn apart(one: Hsla, other: Hsla) -> f32 {
    let (one, other) = (one.to_rgb(), other.to_rgb());
    (one.r - other.r)
        .abs()
        .max((one.g - other.g).abs())
        .max((one.b - other.b).abs())
}

/// Which of several buttons or rows is chosen is said by its tone alone.
#[gpui_kit::test]
fn the_chosen_one_is_told_apart(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, None, cx);
            let (t, theme) = (design::tokens(cx), cx.theme());
            for ground in [t.canvas, t.chrome, t.subtle, t.matte, t.elevated] {
                let button = ground.blend(theme.button);
                let chosen = ground.blend(theme.button_active);
                let far = apart(chosen, button);
                assert!(far >= 0.12, "{mode:?}: buttons {far} on {ground:?}");
                assert!(super::contrast(theme.button_foreground, chosen) >= 4.5);
                let row = ground.blend(theme.secondary_active);
                let far = apart(row, ground);
                assert!(far >= 0.12, "{mode:?}: rows {far} on {ground:?}");
                for ink in [theme.foreground, t.text_secondary] {
                    let ratio = super::contrast(ink, row);
                    assert!(ratio >= 4.5, "{mode:?}: {ink:?} on a chosen row is {ratio}");
                }
            }
        }
    });
}

/// A plain button has no outline, so its tone has to show wherever it stands, also on a
/// card or in a panel of the same colour family.
#[gpui_kit::test]
fn a_plain_button_shows_on_every_surface(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, None, cx);
            let (t, theme) = (design::tokens(cx), cx.theme());
            for ground in [
                t.canvas,
                t.chrome,
                t.canvas.blend(t.glass),
                t.subtle,
                t.matte,
                t.elevated,
                t.canvas.blend(theme.popover),
            ] {
                let rest = ground.blend(theme.button);
                let hover = ground.blend(theme.button_hover);
                let (tone, held) = (
                    super::contrast(rest, ground),
                    super::contrast(hover, ground),
                );
                assert!(tone >= 1.1, "{mode:?}: only {tone} on {ground:?}");
                assert!(held > tone, "{mode:?}: the mouse changes nothing");
                for tone in [rest, hover] {
                    assert!(super::contrast(theme.button_foreground, tone) >= 4.5);
                }
            }
        }
    });
}

/// Glass is see-through, and anything can be behind it: a white picture, a black one, a
/// violet bubble or a line of text.
#[gpui_kit::test]
fn words_on_glass_can_be_read_over_anything(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, None, cx);
            let (t, theme) = (design::tokens(cx), cx.theme());
            let white = gpui_kit::white();
            for glass in [t.glass, theme.popover, t.chat.composer_background] {
                assert!(glass.a < 1., "{mode:?}: nothing shows through");
                for behind in [
                    white,
                    gpui_kit::black(),
                    theme.primary,
                    theme.foreground,
                    t.speech,
                    t.canvas,
                ] {
                    let ground = behind.blend(glass);
                    let inks = [
                        theme.foreground,
                        t.text_secondary,
                        theme.muted_foreground,
                        theme.link,
                    ];
                    for ink in inks {
                        let ratio = super::contrast(ink, ground);
                        assert!(ratio >= 4.5, "{mode:?}: {ink:?} over {behind:?} is {ratio}");
                    }
                }
            }
        }
    });
}
