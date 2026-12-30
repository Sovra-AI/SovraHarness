//! Nothing has an outline, so tones and inks have to do that work: on every surface and
//! in both themes.

use gpui_kit::TestAppContext;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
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
                t.glass,
                t.subtle,
                t.matte,
                t.elevated,
                theme.popover,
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
