//! Compile-time assets; installed builds never depend on the working directory.

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::{
    App, Asset, AssetSource, DevicePixels, ImageCacheError, ImageSource, Rems, RenderImage, Result,
    SharedString, SvgSize, Window, size,
};

pub(crate) const SOVRA_LOGO: &str = "branding/sovra-logo.svg";
const LOGO_BYTES: &[u8] = include_bytes!("../assets/branding/sovra-logo.svg");

#[derive(Debug)]
pub(crate) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == SOVRA_LOGO {
            return Ok(Some(Cow::Borrowed(LOGO_BYTES)));
        }
        // AllAssets: the views use Lucide icons beyond the default subset.
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::AllAssets.list(path)?;
        if SOVRA_LOGO.starts_with(path) {
            paths.push(SOVRA_LOGO.into());
        }
        Ok(paths)
    }
}

/// The logo, drawn for exactly the pixels it has on this screen. Given the file, the toolkit
/// draws it as large as the file says, a thousand points, and shrinks that in one step, which
/// leaves jagged edges.
pub(crate) fn logo(side: Rems) -> ImageSource {
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        let side = side
            .to_pixels(window.rem_size())
            .scale(window.scale_factor());
        window.use_asset::<Logo>(&DevicePixels::from(side), cx)
    })
}

/// The logo with sides of so many pixels.
enum Logo {}

impl Asset for Logo {
    type Source = DevicePixels;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        side: DevicePixels,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            let logo = renderer.parse_svg(LOGO_BYTES)?;
            Ok(renderer.render_parsed(&logo, SvgSize::Size(size(side, side)))?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn the_logo_is_drawn_at_the_size_it_has_and_its_edges_are_smooth(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        for side in [18, 36, 144] {
            cx.update(|cx| cx.fetch_asset::<Logo>(&DevicePixels(side)));
            cx.run_until_parked();
            let image = cx
                .update(|cx| cx.fetch_asset::<Logo>(&DevicePixels(side)))
                .expect("the logo is drawn by now")
                .expect("the logo is a picture");
            assert_eq!(image.size(0), size(DevicePixels(side), DevicePixels(side)));
            let (pixels, _) = image.as_bytes(0).unwrap().as_chunks::<4>();
            let on_an_edge = pixels.iter().filter(|p| (1..255).contains(&p[3])).count();
            // Its outline is longer than one side, and passes through pixels in part.
            assert!(on_an_edge > usize::try_from(side).unwrap(), "{on_an_edge}");
        }
    }

    #[gpui_kit::test]
    fn bundled_logo_renders_in_colour_and_keeps_component_icons(cx: &mut gpui_kit::TestAppContext) {
        let bytes = Assets.load(SOVRA_LOGO).unwrap().unwrap();
        cx.update(|cx| {
            let image = cx.svg_renderer().render_single_frame(&bytes, 0.05).unwrap();
            let pixels = image.as_bytes(0).unwrap();
            assert!(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 0 && p[0] != p[1])
            );
        });
        assert!(Assets.load("icons/check.svg").unwrap().is_some());
        assert!(Assets.load("branding/missing.svg").is_err());
        assert_eq!(
            Assets.list("branding/").unwrap(),
            vec![SharedString::from(SOVRA_LOGO)]
        );
    }
}
