//! Tile cache, Web Mercator compositor, and per-card zoom/selection state for
//! place maps shown inside chat replies.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use gpui_kit::{Image, ImageFormat};
use image::{ImageEncoder as _, Rgba, RgbaImage, codecs::png::PngEncoder};
use sovra_core::Command;
use sovra_core::map::{MapViewport, TILE_SIZE, TileCoord, dark_mode_tile_pixel};

/// Internal composited bitmap size (exact 16:9 ratio matching `MapTokens`).
pub(crate) const MAP_BITMAP_WIDTH: u32 = 640;
pub(crate) const MAP_BITMAP_HEIGHT: u32 = 360;

const MAX_COMPOSED_CACHE: usize = 32;
const MAX_STORED_TILES: usize = 256;

#[derive(Debug, Clone)]
enum TileEntry {
    Loading,
    Ready(Arc<RgbaImage>),
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ComposeKey {
    zoom: u8,
    width_px: u32,
    height_px: u32,
    dark: bool,
    tiles: Vec<(TileCoord, i32, i32, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TilesStatus {
    Ready,
    Loading,
    Unavailable,
}

#[derive(Default)]
pub(crate) struct MapState {
    tiles: HashMap<TileCoord, TileEntry>,
    tile_order: Vec<TileCoord>,
    composed_cache: HashMap<ComposeKey, Arc<Image>>,
    zoom_deltas: HashMap<String, i8>,
    selected_pins: HashMap<String, usize>,
}

impl MapState {
    pub(crate) fn zoom_delta(&self, path: &str) -> i8 {
        self.zoom_deltas.get(path).copied().unwrap_or(0)
    }

    pub(crate) fn adjust_zoom(&mut self, path: &str, delta: i8) {
        let next = self.zoom_delta(path).saturating_add(delta).clamp(-12, 12);
        if next == 0 {
            self.zoom_deltas.remove(path);
        } else {
            self.zoom_deltas.insert(path.to_owned(), next);
        }
    }

    pub(crate) fn reset_zoom(&mut self, path: &str) {
        self.zoom_deltas.remove(path);
    }

    pub(crate) fn selected_pin(&self, path: &str) -> Option<usize> {
        self.selected_pins.get(path).copied()
    }

    pub(crate) fn toggle_pin(&mut self, path: &str, index: usize) {
        if self.selected_pins.get(path).copied() == Some(index) {
            self.selected_pins.remove(path);
        } else {
            self.selected_pins.insert(path.to_owned(), index);
        }
    }

    /// Collect missing tiles in `viewport`, mark them as loading, and return
    /// the command batch to send to the runtime (if any).
    pub(crate) fn request_missing_tiles(&mut self, viewport: &MapViewport) -> Option<Command> {
        let mut missing = Vec::new();
        for tile in &viewport.tiles {
            if !self.tiles.contains_key(&tile.coord) {
                self.insert_tile(tile.coord, TileEntry::Loading);
                missing.push(tile.coord);
            }
        }
        (!missing.is_empty()).then_some(Command::FetchMapTiles { tiles: missing })
    }

    /// Store one tile response from the runtime. Returns `true` when the view
    /// should redraw.
    pub(crate) fn on_tile_loaded(&mut self, coord: TileCoord, png: Option<Vec<u8>>) -> bool {
        let entry = png
            .and_then(|bytes| {
                image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()
            })
            .map_or(TileEntry::Failed, |decoded| {
                TileEntry::Ready(Arc::new(decoded.to_rgba8()))
            });
        self.insert_tile(coord, entry);
        self.composed_cache.clear();
        true
    }

    pub(crate) fn status(&self, viewport: &MapViewport) -> TilesStatus {
        let mut ready = 0usize;
        let mut loading = 0usize;
        let mut failed = 0usize;
        for tile in &viewport.tiles {
            match self.tiles.get(&tile.coord) {
                Some(TileEntry::Ready(_)) => ready += 1,
                Some(TileEntry::Loading) | None => loading += 1,
                Some(TileEntry::Failed) => failed += 1,
            }
        }
        if loading > 0 && ready == 0 {
            TilesStatus::Loading
        } else if failed > 0 && ready == 0 {
            TilesStatus::Unavailable
        } else {
            TilesStatus::Ready
        }
    }

    /// Composite all ready tiles (or a subtle cartographic grid while loading
    /// or offline) into one cached PNG image matching `viewport`.
    pub(crate) fn composed_image(&mut self, viewport: &MapViewport, dark: bool) -> Arc<Image> {
        let key = ComposeKey {
            zoom: viewport.zoom,
            width_px: viewport.width_px,
            height_px: viewport.height_px,
            dark,
            tiles: viewport
                .tiles
                .iter()
                .map(|tile| {
                    let ready = matches!(self.tiles.get(&tile.coord), Some(TileEntry::Ready(_)));
                    (tile.coord, tile.dx, tile.dy, ready)
                })
                .collect(),
        };
        if let Some(cached) = self.composed_cache.get(&key) {
            return Arc::clone(cached);
        }

        let image = Arc::new(build_composed_image(viewport, &self.tiles, dark));
        if self.composed_cache.len() >= MAX_COMPOSED_CACHE {
            self.composed_cache.clear();
        }
        self.composed_cache.insert(key, Arc::clone(&image));
        image
    }

    fn insert_tile(&mut self, coord: TileCoord, entry: TileEntry) {
        if !self.tiles.contains_key(&coord) {
            if self.tile_order.len() >= MAX_STORED_TILES
                && let Some(oldest) = self.tile_order.first().copied()
            {
                self.tile_order.remove(0);
                self.tiles.remove(&oldest);
            }
            self.tile_order.push(coord);
        }
        self.tiles.insert(coord, entry);
    }
}

fn build_composed_image(
    viewport: &MapViewport,
    tiles: &HashMap<TileCoord, TileEntry>,
    dark: bool,
) -> Image {
    let width = viewport.width_px.max(1);
    let height = viewport.height_px.max(1);
    let (bg, grid_minor, grid_major) = if dark {
        (
            Rgba([28, 31, 41, 255]),
            Rgba([40, 44, 58, 255]),
            Rgba([54, 59, 76, 255]),
        )
    } else {
        (
            Rgba([235, 238, 244, 255]),
            Rgba([220, 224, 232, 255]),
            Rgba([203, 209, 220, 255]),
        )
    };
    let mut canvas = RgbaImage::from_pixel(width, height, bg);
    // Subtle cartographic grid shown while tiles load or when offline.
    for y in 0..height {
        let major_y = y % 64 == 0;
        let minor_y = y % 32 == 0;
        for x in 0..width {
            if major_y || x % 64 == 0 {
                canvas.put_pixel(x, y, grid_major);
            } else if minor_y || x % 32 == 0 {
                canvas.put_pixel(x, y, grid_minor);
            }
        }
    }

    let width_i = i32::try_from(width).unwrap_or(i32::MAX);
    let height_i = i32::try_from(height).unwrap_or(i32::MAX);
    let tile_i = i32::try_from(TILE_SIZE).unwrap_or(256);

    for placed in &viewport.tiles {
        let Some(TileEntry::Ready(tile_img)) = tiles.get(&placed.coord) else {
            continue;
        };
        let src_w = i32::try_from(tile_img.width())
            .unwrap_or(tile_i)
            .min(tile_i);
        let src_h = i32::try_from(tile_img.height())
            .unwrap_or(tile_i)
            .min(tile_i);

        let dest_x0 = placed.dx.max(0);
        let dest_y0 = placed.dy.max(0);
        let dest_x1 = placed.dx.saturating_add(src_w).min(width_i);
        let dest_y1 = placed.dy.saturating_add(src_h).min(height_i);
        if dest_x0 >= dest_x1 || dest_y0 >= dest_y1 {
            continue;
        }

        for dy in dest_y0..dest_y1 {
            let sy = u32::try_from(dy - placed.dy).unwrap_or(0);
            let uy = u32::try_from(dy).unwrap_or(0);
            for dx in dest_x0..dest_x1 {
                let sx = u32::try_from(dx - placed.dx).unwrap_or(0);
                let ux = u32::try_from(dx).unwrap_or(0);
                let pixel = tile_img.get_pixel(sx, sy);
                let out = if dark {
                    let (r, g, b) = dark_mode_tile_pixel(pixel[0], pixel[1], pixel[2]);
                    Rgba([r, g, b, pixel[3]])
                } else {
                    *pixel
                };
                canvas.put_pixel(ux, uy, out);
            }
        }
    }

    let mut encoded = Vec::new();
    let encoder = PngEncoder::new(Cursor::new(&mut encoded));
    let _ = encoder.write_image(
        canvas.as_raw(),
        width,
        height,
        image::ExtendedColorType::Rgba8,
    );
    Image::from_bytes(ImageFormat::Png, encoded)
}
