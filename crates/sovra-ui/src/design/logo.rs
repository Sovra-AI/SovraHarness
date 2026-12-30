//! The Sovra logo, sharp at every size.

use std::sync::Arc;

use gpui_kit::{
    App, Asset, AssetSource as _, DevicePixels, ImageCacheError, ImageSource, Rems, RenderImage,
    SvgSize, Window, size,
};

use crate::assets::{Assets, SOVRA_LOGO};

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
            let file = Assets.load(SOVRA_LOGO).ok().flatten();
            let file = file.ok_or_else(|| ImageCacheError::Asset(SOVRA_LOGO.into()))?;
            let logo = renderer.parse_svg(&file)?;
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
}
