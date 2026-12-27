//! Tile cache, per-tile GPU image handles, and interactive camera state for
//! place maps shown inside chat replies.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use gpui_kit::{Bounds, Image, ImageFormat, Pixels, Point};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ImageEncoder as _, Rgba, RgbaImage};
use sovra_core::Command;
use sovra_core::map::{MapCamera, MapViewport, TileCoord, dark_mode_tile_pixel};

/// Internal logical map frame size (exact 16:9 ratio matching `MapTokens`).
pub(crate) const MAP_BITMAP_WIDTH: u32 = 640;
pub(crate) const MAP_BITMAP_HEIGHT: u32 = 360;

const MAX_STORED_TILES: usize = 256;
/// Accumulated smooth scroll-wheel lines per integer OSM zoom step.
const SCROLL_LINES_PER_ZOOM: f32 = 2.0;
/// Accumulated trackpad pinch delta per integer OSM zoom step.
const PINCH_DELTA_PER_ZOOM: f32 = 0.25;

#[derive(Debug, Clone)]
enum TileEntry {
    Loading,
    Ready {
        light: Arc<Image>,
        dark: Option<Arc<Image>>,
        raw_rgba: Arc<RgbaImage>,
    },
    Failed,
}

#[derive(Debug, Clone)]
struct ActiveMapDrag {
    path: String,
    last: Point<Pixels>,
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
    grid_light: Option<Arc<Image>>,
    grid_dark: Option<Arc<Image>>,
    cameras: HashMap<String, MapCamera>,
    bounds: HashMap<String, Bounds<Pixels>>,
    last_viewports: HashMap<String, (u8, u8)>,
    drag: Option<ActiveMapDrag>,
    scroll_accum: HashMap<String, f32>,
    pinch_accum: HashMap<String, f32>,
    selected_pins: HashMap<String, usize>,
}

impl MapState {
    pub(crate) fn camera(&self, path: &str) -> MapCamera {
        self.cameras.get(path).copied().unwrap_or_default()
    }

    pub(crate) fn is_default_view(&self, path: &str) -> bool {
        self.camera(path).is_default()
    }

    pub(crate) fn reset_camera(&mut self, path: &str) {
        self.cameras.remove(path);
        self.scroll_accum.remove(path);
        self.pinch_accum.remove(path);
    }

    pub(crate) fn set_bounds(&mut self, path: &str, bounds: Bounds<Pixels>) {
        if let Some(existing) = self.bounds.get_mut(path) {
            *existing = bounds;
        } else {
            self.bounds.insert(path.to_owned(), bounds);
        }
    }

    pub(crate) fn record_viewport(&mut self, path: &str, viewport: &MapViewport) {
        let zooms = (viewport.base_zoom, viewport.zoom);
        if let Some(existing) = self.last_viewports.get_mut(path) {
            *existing = zooms;
        } else {
            self.last_viewports.insert(path.to_owned(), zooms);
        }
    }

    pub(crate) fn is_dragging(&self, path: &str) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.path == path)
    }

    pub(crate) fn start_drag(&mut self, path: &str, pos: Point<Pixels>) {
        self.drag = Some(ActiveMapDrag {
            path: path.to_owned(),
            last: pos,
        });
    }

    pub(crate) fn update_drag(&mut self, path: &str, pos: Point<Pixels>) -> bool {
        let Some(active) = self.drag.as_mut() else {
            return false;
        };
        if active.path != path {
            return false;
        }
        let delta = pos - active.last;
        let dx_screen = f64::from(f32::from(delta.x));
        let dy_screen = f64::from(f32::from(delta.y));
        if dx_screen.abs() <= f64::EPSILON && dy_screen.abs() <= f64::EPSILON {
            return false;
        }
        active.last = pos;

        let (_, current_zoom) = self.last_viewports.get(path).copied().unwrap_or((
            sovra_core::map::DEFAULT_SINGLE_ZOOM,
            sovra_core::map::DEFAULT_SINGLE_ZOOM,
        ));
        let (scale_x, scale_y) = self.bounds_to_bitmap_scale(path);
        let camera = self.cameras.entry(path.to_owned()).or_default();
        camera.pan_by_pixels(dx_screen * scale_x, dy_screen * scale_y, current_zoom);
        if camera.is_default() {
            self.cameras.remove(path);
        }
        true
    }

    pub(crate) fn end_drag(&mut self, path: &str) -> bool {
        if self.drag.as_ref().is_some_and(|drag| drag.path == path) {
            self.drag = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn zoom_at_point(
        &mut self,
        path: &str,
        delta: i8,
        pos: Option<Point<Pixels>>,
    ) -> bool {
        if delta == 0 {
            return false;
        }
        let Some(&(base_zoom, _)) = self.last_viewports.get(path) else {
            return false;
        };
        let (cursor_x, cursor_y) = pos.map_or((0.5, 0.5), |point| self.cursor_ratio(path, point));
        let camera = self.cameras.entry(path.to_owned()).or_default();
        let changed = camera.zoom_around(
            delta,
            base_zoom,
            cursor_x,
            cursor_y,
            MAP_BITMAP_WIDTH,
            MAP_BITMAP_HEIGHT,
        );
        if camera.is_default() {
            self.cameras.remove(path);
        }
        changed
    }

    pub(crate) fn apply_scroll_lines(
        &mut self,
        path: &str,
        lines: f32,
        discrete: bool,
        pos: Point<Pixels>,
    ) -> bool {
        if !lines.is_finite() || lines == 0.0 {
            return false;
        }
        if discrete {
            self.scroll_accum.remove(path);
            let step: i8 = if lines > 0.0 { 1 } else { -1 };
            return self.zoom_at_point(path, step, Some(pos));
        }
        let total = {
            let entry = self.scroll_accum.entry(path.to_owned()).or_default();
            *entry += lines;
            *entry
        };
        let mut changed = false;
        let mut remaining = total;
        while remaining >= SCROLL_LINES_PER_ZOOM {
            remaining -= SCROLL_LINES_PER_ZOOM;
            if self.zoom_at_point(path, 1, Some(pos)) {
                changed = true;
            } else {
                remaining = 0.0;
                break;
            }
        }
        while remaining <= -SCROLL_LINES_PER_ZOOM {
            remaining += SCROLL_LINES_PER_ZOOM;
            if self.zoom_at_point(path, -1, Some(pos)) {
                changed = true;
            } else {
                remaining = 0.0;
                break;
            }
        }
        if remaining.abs() <= f32::EPSILON {
            self.scroll_accum.remove(path);
        } else {
            self.scroll_accum.insert(path.to_owned(), remaining);
        }
        changed
    }

    pub(crate) fn apply_pinch(&mut self, path: &str, delta: f32, pos: Point<Pixels>) -> bool {
        if !delta.is_finite() || delta == 0.0 {
            return false;
        }
        let total = {
            let entry = self.pinch_accum.entry(path.to_owned()).or_default();
            *entry += delta;
            *entry
        };
        let mut changed = false;
        let mut remaining = total;
        while remaining >= PINCH_DELTA_PER_ZOOM {
            remaining -= PINCH_DELTA_PER_ZOOM;
            if self.zoom_at_point(path, 1, Some(pos)) {
                changed = true;
            } else {
                remaining = 0.0;
                break;
            }
        }
        while remaining <= -PINCH_DELTA_PER_ZOOM {
            remaining += PINCH_DELTA_PER_ZOOM;
            if self.zoom_at_point(path, -1, Some(pos)) {
                changed = true;
            } else {
                remaining = 0.0;
                break;
            }
        }
        if remaining.abs() <= f32::EPSILON {
            self.pinch_accum.remove(path);
        } else {
            self.pinch_accum.insert(path.to_owned(), remaining);
        }
        changed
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
                let decoded =
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?;
                Some(TileEntry::Ready {
                    light: Arc::new(Image::from_bytes(ImageFormat::Png, bytes)),
                    dark: None,
                    raw_rgba: Arc::new(decoded.to_rgba8()),
                })
            })
            .unwrap_or(TileEntry::Failed);
        self.insert_tile(coord, entry);
        true
    }

    pub(crate) fn status(&self, viewport: &MapViewport) -> TilesStatus {
        let mut ready = 0usize;
        let mut loading = 0usize;
        let mut failed = 0usize;
        for tile in &viewport.tiles {
            match self.tiles.get(&tile.coord) {
                Some(TileEntry::Ready { .. }) => ready += 1,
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

    /// Return the cached GPU image handle for one loaded tile, encoding the
    /// dark-mode variant once on first request.
    pub(crate) fn tile_image(&mut self, coord: TileCoord, dark: bool) -> Option<Arc<Image>> {
        let entry = self.tiles.get_mut(&coord)?;
        let TileEntry::Ready {
            light,
            dark: dark_slot,
            raw_rgba,
        } = entry
        else {
            return None;
        };
        if !dark {
            return Some(Arc::clone(light));
        }
        if let Some(cached) = dark_slot {
            return Some(Arc::clone(cached));
        }
        let encoded = Arc::new(encode_dark_tile(raw_rgba));
        *dark_slot = Some(Arc::clone(&encoded));
        Some(encoded)
    }

    /// Return a cached cartographic grid backdrop shown beneath tiles while
    /// loading or when offline.
    pub(crate) fn grid_image(&mut self, dark: bool) -> Arc<Image> {
        let slot = if dark {
            &mut self.grid_dark
        } else {
            &mut self.grid_light
        };
        if let Some(cached) = slot {
            return Arc::clone(cached);
        }
        let image = Arc::new(build_grid_image(MAP_BITMAP_WIDTH, MAP_BITMAP_HEIGHT, dark));
        *slot = Some(Arc::clone(&image));
        image
    }

    fn bounds_to_bitmap_scale(&self, path: &str) -> (f64, f64) {
        let Some(bounds) = self.bounds.get(path) else {
            return (1.0, 1.0);
        };
        let w = f64::from(f32::from(bounds.size.width));
        let h = f64::from(f32::from(bounds.size.height));
        let sx = if w > 1.0 {
            f64::from(MAP_BITMAP_WIDTH) / w
        } else {
            1.0
        };
        let sy = if h > 1.0 {
            f64::from(MAP_BITMAP_HEIGHT) / h
        } else {
            1.0
        };
        (sx, sy)
    }

    fn cursor_ratio(&self, path: &str, pos: Point<Pixels>) -> (f64, f64) {
        let Some(bounds) = self.bounds.get(path) else {
            return (0.5, 0.5);
        };
        let w = f64::from(f32::from(bounds.size.width));
        let h = f64::from(f32::from(bounds.size.height));
        if w <= 1.0 || h <= 1.0 {
            return (0.5, 0.5);
        }
        let rx = (f64::from(f32::from(pos.x - bounds.origin.x)) / w).clamp(0.0, 1.0);
        let ry = (f64::from(f32::from(pos.y - bounds.origin.y)) / h).clamp(0.0, 1.0);
        (rx, ry)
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

fn encode_dark_tile(source: &RgbaImage) -> Image {
    let mut transformed = RgbaImage::new(source.width(), source.height());
    for (x, y, pixel) in source.enumerate_pixels() {
        let (r, g, b) = dark_mode_tile_pixel(pixel[0], pixel[1], pixel[2]);
        transformed.put_pixel(x, y, Rgba([r, g, b, pixel[3]]));
    }
    encode_fast_png(&transformed)
}

fn build_grid_image(width: u32, height: u32, dark: bool) -> Image {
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
    let mut canvas = RgbaImage::from_pixel(width.max(1), height.max(1), bg);
    for y in 0..canvas.height() {
        let major_y = y % 64 == 0;
        let minor_y = y % 32 == 0;
        for x in 0..canvas.width() {
            if major_y || x % 64 == 0 {
                canvas.put_pixel(x, y, grid_major);
            } else if minor_y || x % 32 == 0 {
                canvas.put_pixel(x, y, grid_minor);
            }
        }
    }
    encode_fast_png(&canvas)
}

fn encode_fast_png(image: &RgbaImage) -> Image {
    let mut encoded = Vec::new();
    let encoder = PngEncoder::new_with_quality(
        Cursor::new(&mut encoded),
        CompressionType::Fast,
        FilterType::NoFilter,
    );
    let _ = encoder.write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    );
    Image::from_bytes(ImageFormat::Png, encoded)
}
