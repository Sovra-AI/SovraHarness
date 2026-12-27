//! Pure Web Mercator (EPSG:3857) slippy-map geometry, OpenStreetMap URLs, and
//! dark-theme tile colour transform. No IO, no GUI, no async runtime.

use crate::agui::MapPlace;
use serde::{Deserialize, Serialize};

/// Standard raster slippy-map tile edge in pixels.
pub const TILE_SIZE: u32 = 256;
/// Widest interactive zoom level allowed for place maps.
pub const MIN_ZOOM: u8 = 1;
/// Closest interactive zoom level allowed for place maps.
pub const MAX_ZOOM: u8 = 18;
/// Default zoom level when framing a single located place.
pub const DEFAULT_SINGLE_ZOOM: u8 = 15;
/// Hard cap on tiles requested or drawn for one viewport.
pub const MAX_TILES_PER_VIEW: usize = 25;
/// Required OpenStreetMap copyright/license page.
pub const OSM_COPYRIGHT_URL: &str = "https://www.openstreetmap.org/copyright";

/// Web Mercator vertical latitude limit (`arctan(sinh(pi))` in degrees).
const MAX_MERCATOR_LAT: f64 = 85.051_128_78;
/// Minimum centre-to-centre separation in viewport pixels between rendered pins.
const MIN_PIN_SEPARATION_PX: f64 = 16.0;

/// One raster slippy-map tile coordinate (`z/x/y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TileCoord {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileCoord {
    /// Returns `true` when `z` is in [`MIN_ZOOM..=MAX_ZOOM`] and `x`, `y` are in `0..2^z`.
    #[must_use]
    pub fn is_valid(self) -> bool {
        if !(MIN_ZOOM..=MAX_ZOOM).contains(&self.z) {
            return false;
        }
        let side = 1_u32 << u32::from(self.z);
        self.x < side && self.y < side
    }
}

/// A tile placed inside a pixel viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportTile {
    pub coord: TileCoord,
    /// Top-left X offset relative to the viewport origin in pixels (may be negative).
    pub dx: i32,
    /// Top-left Y offset relative to the viewport origin in pixels (may be negative).
    pub dy: i32,
}

/// One place pin projected onto `[0, 1] × [0, 1]` viewport ratios.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectedPin {
    /// Index into the original `places` slice.
    pub index: usize,
    pub x_ratio: f32,
    pub y_ratio: f32,
    pub in_view: bool,
}

/// Complete tile layout and projected pin positions for a map frame.
#[derive(Debug, Clone, PartialEq)]
pub struct MapViewport {
    pub center_lat: f64,
    pub center_lon: f64,
    pub zoom: u8,
    pub width_px: u32,
    pub height_px: u32,
    pub tiles: Vec<ViewportTile>,
    pub pins: Vec<ProjectedPin>,
}

/// Canonical OpenStreetMap standard raster tile URL.
#[must_use]
pub fn tile_url(coord: TileCoord) -> String {
    format!(
        "https://tile.openstreetmap.org/{}/{}/{}.png",
        coord.z, coord.x, coord.y
    )
}

/// Open a specific geographic coordinate on OpenStreetMap.
#[must_use]
pub fn osm_place_url(lat: f64, lon: f64, zoom: u8) -> String {
    let clamped_lat = lat.clamp(-90.0, 90.0);
    let clamped_lon = lon.clamp(-180.0, 180.0);
    let z = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    format!(
        "https://www.openstreetmap.org/?mlat={clamped_lat:.6}&mlon={clamped_lon:.6}#map={z}/{clamped_lat:.6}/{clamped_lon:.6}"
    )
}

/// Normalized Web Mercator `(x, y)` in `[0, 1]` where `(0, 0)` is north-west.
#[must_use]
pub fn project_mercator(lat: f64, lon: f64) -> (f64, f64) {
    let lat_clamped = lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
    let lat_rad = lat_clamped.to_radians();
    let x = (lon + 180.0) / 360.0;
    let y = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / std::f64::consts::PI) / 2.0;
    (x.rem_euclid(1.0), y.clamp(0.0, 1.0))
}

/// Inverse of [`project_mercator`] for latitude only.
fn unproject_mercator_lat(y: f64) -> f64 {
    let n = std::f64::consts::PI * (1.0 - 2.0 * y.clamp(0.0, 1.0));
    n.sinh().atan().to_degrees()
}

/// Normalize longitude to `[-180, 180)`.
fn wrap_lon(lon: f64) -> f64 {
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

/// Find the shortest arc covering all normalized longitudes in `[0, 1)`.
/// Returns `(west_x, span_x)` where `west_x + span_x` may exceed `1.0` when
/// crossing the antimeridian.
fn shortest_lon_arc(xs: &[f64]) -> (f64, f64) {
    let mut sorted = xs.to_vec();
    sorted.sort_by(f64::total_cmp);
    if sorted.len() <= 1 {
        return (sorted.first().copied().unwrap_or(0.5), 0.0);
    }
    let mut largest_gap = -1.0_f64;
    let mut gap_start_idx = 0;
    for i in 0..sorted.len() {
        let current = sorted[i];
        let next = if i + 1 < sorted.len() {
            sorted[i + 1]
        } else {
            sorted[0] + 1.0
        };
        let gap = next - current;
        if gap > largest_gap {
            largest_gap = gap;
            gap_start_idx = i;
        }
    }
    let west_x = sorted[(gap_start_idx + 1) % sorted.len()];
    let span_x = (1.0 - largest_gap).clamp(0.0, 1.0);
    (west_x, span_x)
}

/// Compute the Web Mercator viewport, covering tiles, and projected pin ratios
/// for `places`. Returns `None` if no place has valid coordinates or dimensions
/// are zero.
#[must_use]
pub fn compute_viewport(
    places: &[MapPlace],
    width_px: u32,
    height_px: u32,
    zoom_delta: i8,
) -> Option<MapViewport> {
    if width_px == 0 || height_px == 0 {
        return None;
    }
    let located: Vec<(usize, f64, f64, f64, f64)> = places
        .iter()
        .enumerate()
        .filter_map(|(index, place)| {
            let (lat, lon) = place.coordinates()?;
            let (mx, my) = project_mercator(lat, lon);
            Some((index, lat, lon, mx, my))
        })
        .collect();
    if located.is_empty() {
        return None;
    }

    let xs: Vec<f64> = located.iter().map(|entry| entry.3).collect();
    let (west_x, span_x) = shortest_lon_arc(&xs);
    let min_y = located
        .iter()
        .map(|entry| entry.4)
        .fold(f64::INFINITY, f64::min);
    let max_y = located
        .iter()
        .map(|entry| entry.4)
        .fold(f64::NEG_INFINITY, f64::max);
    let span_y = (max_y - min_y).max(0.0);

    let center_x = (west_x + span_x / 2.0).rem_euclid(1.0);
    let center_y = f64::midpoint(min_y, max_y).clamp(0.0, 1.0);
    let center_lon = wrap_lon(center_x * 360.0 - 180.0);
    let center_lat = unproject_mercator_lat(center_y);

    let width_f = f64::from(width_px);
    let height_f = f64::from(height_px);
    let tile_f = f64::from(TILE_SIZE);

    let base_zoom = if located.len() == 1 || (span_x <= f64::EPSILON && span_y <= f64::EPSILON) {
        DEFAULT_SINGLE_ZOOM
    } else {
        // Reserve horizontal and vertical padding so pins and labels stay clear of edges.
        let avail_w = (width_f * (1.0 - 0.18 * 2.0)).max(tile_f * 0.25);
        let avail_h = (height_f * (1.0 - 0.22 * 2.0)).max(tile_f * 0.25);
        let zx = if span_x > f64::EPSILON {
            (avail_w / (span_x * tile_f)).log2()
        } else {
            f64::from(MAX_ZOOM)
        };
        let zy = if span_y > f64::EPSILON {
            (avail_h / (span_y * tile_f)).log2()
        } else {
            f64::from(MAX_ZOOM)
        };
        let fit = zx.min(zy).floor();
        if fit.is_finite() {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "fit is clamped into MIN_ZOOM..=MAX_ZOOM before casting to u8"
            )]
            {
                fit.clamp(f64::from(MIN_ZOOM), f64::from(MAX_ZOOM)) as u8
            }
        } else {
            DEFAULT_SINGLE_ZOOM
        }
    };

    let zoom_i = (i16::from(base_zoom) + i16::from(zoom_delta))
        .clamp(i16::from(MIN_ZOOM), i16::from(MAX_ZOOM));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "zoom_i is clamped into MIN_ZOOM..=MAX_ZOOM"
    )]
    let zoom = zoom_i as u8;

    let side_tiles = 1_u32 << u32::from(zoom);
    let side_i64 = i64::from(side_tiles);
    let world_px = f64::from(side_tiles) * tile_f;
    let center_px_x = center_x * world_px;
    let center_px_y = center_y * world_px;
    let origin_px_x = center_px_x - width_f / 2.0;
    let origin_px_y = center_px_y - height_f / 2.0;

    #[expect(
        clippy::cast_possible_truncation,
        reason = "tile indices fit comfortably inside i64 for zoom <= 18"
    )]
    let (tile_x0, tile_x1, tile_y0, tile_y1) = (
        (origin_px_x / tile_f).floor() as i64,
        ((origin_px_x + width_f - 1.0) / tile_f).floor() as i64,
        (origin_px_y / tile_f).floor() as i64,
        ((origin_px_y + height_f - 1.0) / tile_f).floor() as i64,
    );

    let mut tiles = Vec::new();
    'rows: for ty in tile_y0..=tile_y1 {
        if ty < 0 || ty >= side_i64 {
            continue;
        }
        for tx in tile_x0..=tile_x1 {
            if tiles.len() >= MAX_TILES_PER_VIEW {
                break 'rows;
            }
            let wrapped_x = tx.rem_euclid(side_i64);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "wrapped_x and ty are bounded inside 0..side_tiles (<= 2^18)"
            )]
            let coord = TileCoord {
                z: zoom,
                x: wrapped_x as u32,
                y: ty as u32,
            };
            #[expect(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                reason = "tile pixel offsets relative to the viewport fit inside i32"
            )]
            let (dx, dy) = (
                (tx as f64 * tile_f - origin_px_x).round() as i32,
                (ty as f64 * tile_f - origin_px_y).round() as i32,
            );
            tiles.push(ViewportTile { coord, dx, dy });
        }
    }

    // Project every located place, choosing the shortest wrapped X offset.
    let mut raw_pins: Vec<(usize, f64, f64, bool)> = located
        .iter()
        .map(|&(index, _lat, _lon, mx, my)| {
            let mut dx_world = mx - center_x;
            if dx_world > 0.5 {
                dx_world -= 1.0;
            } else if dx_world < -0.5 {
                dx_world += 1.0;
            }
            let px_x = width_f / 2.0 + dx_world * world_px;
            let px_y = height_f / 2.0 + (my - center_y) * world_px;
            let in_view = px_x >= 0.0 && px_x <= width_f && px_y >= 0.0 && px_y <= height_f;
            (index, px_x, px_y, in_view)
        })
        .collect();

    separate_overlapping_pins(&mut raw_pins, width_f, height_f);

    let pins = raw_pins
        .into_iter()
        .map(|(index, px_x, px_y, in_view)| {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "ratio is normalized to 0..=1"
            )]
            ProjectedPin {
                index,
                x_ratio: (px_x / width_f).clamp(0.0, 1.0) as f32,
                y_ratio: (px_y / height_f).clamp(0.0, 1.0) as f32,
                in_view,
            }
        })
        .collect();

    Some(MapViewport {
        center_lat,
        center_lon,
        zoom,
        width_px,
        height_px,
        tiles,
        pins,
    })
}

/// Apply a small deterministic radial offset to pins that share essentially the
/// same viewport pixel so every numbered marker remains visible and clickable.
fn separate_overlapping_pins(pins: &mut [(usize, f64, f64, bool)], width: f64, height: f64) {
    let mut visited = vec![false; pins.len()];
    for i in 0..pins.len() {
        if visited[i] || !pins[i].3 {
            continue;
        }
        let mut group = vec![i];
        visited[i] = true;
        for j in (i + 1)..pins.len() {
            if visited[j] || !pins[j].3 {
                continue;
            }
            let dist = (pins[i].1 - pins[j].1).hypot(pins[i].2 - pins[j].2);
            if dist < MIN_PIN_SEPARATION_PX {
                visited[j] = true;
                group.push(j);
            }
        }
        if group.len() > 1 {
            #[expect(
                clippy::cast_precision_loss,
                reason = "group size is capped by the number of places in a message"
            )]
            let count = group.len() as f64;
            let radius = (MIN_PIN_SEPARATION_PX * 0.75).max(count * 3.0);
            for (slot, &pin_idx) in group.iter().enumerate() {
                #[expect(clippy::cast_precision_loss, reason = "slot index is small")]
                let angle = 2.0 * std::f64::consts::PI * (slot as f64) / count;
                pins[pin_idx].1 = (pins[pin_idx].1 + radius * angle.cos()).clamp(8.0, width - 8.0);
                pins[pin_idx].2 = (pins[pin_idx].2 + radius * angle.sin()).clamp(8.0, height - 8.0);
            }
        }
    }
}

/// Transform a bright OpenStreetMap raster pixel for dark-theme display using
/// inversion + 180° hue rotation + balanced slate contrast so water reads navy,
/// land reads charcoal-slate, and labels stay crisp and legible.
#[must_use]
pub fn dark_mode_tile_pixel(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    // 1. Invert luminance/channels (equivalent to CSS invert(100%)).
    let ir = 1.0 - f32::from(r) / 255.0;
    let ig = 1.0 - f32::from(g) / 255.0;
    let ib = 1.0 - f32::from(b) / 255.0;

    // 2. Rotate hue by 180° (standard W3C CSS Filter Effects matrix).
    let hr = (-0.574) * ir + 1.430 * ig + 0.144 * ib;
    let hg = 0.426 * ir + 0.430 * ig + 0.144 * ib;
    let hb = 0.426 * ir + 1.430 * ig - 0.856 * ib;

    // 3. Soft contrast + slight brightness lift so streets/labels read well on dark UI.
    let tone = |v: f32| -> u8 {
        let clamped = v.clamp(0.0, 1.0);
        let shaped = ((clamped - 0.5) * 0.92 + 0.5) * 0.96 + 0.03;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "value is clamped to 0.0..=255.0 before rounding"
        )]
        {
            (shaped.clamp(0.0, 1.0) * 255.0).round() as u8
        }
    };
    (tone(hr), tone(hg), tone(hb))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agui::{latitude_micro, longitude_micro};

    fn place(name: &str, lat: Option<f64>, lon: Option<f64>) -> MapPlace {
        MapPlace {
            name: name.to_owned(),
            area: String::new(),
            description: String::new(),
            latitude_micro: lat.and_then(latitude_micro),
            longitude_micro: lon.and_then(longitude_micro),
        }
    }

    #[test]
    fn unlocated_places_return_no_viewport() {
        let places = vec![place("No coords", None, None)];
        assert!(compute_viewport(&places, 640, 360, 0).is_none());
        assert!(compute_viewport(&[], 640, 360, 0).is_none());
        assert!(compute_viewport(&[place("Dubai", Some(25.2), Some(55.27))], 0, 360, 0).is_none());
    }

    #[test]
    fn single_place_centers_at_default_zoom_and_clamps_delta() {
        let places = vec![place("Warehouse Gym", Some(25.0422), Some(55.1494))];
        let vp = compute_viewport(&places, 640, 360, 0).expect("viewport");
        assert_eq!(vp.zoom, DEFAULT_SINGLE_ZOOM);
        assert_eq!(vp.pins.len(), 1);
        assert!(vp.pins[0].in_view);
        assert!((vp.pins[0].x_ratio - 0.5).abs() < 0.01);
        assert!((vp.pins[0].y_ratio - 0.5).abs() < 0.01);
        assert_ne!(vp.tiles.len(), 0);
        assert!(vp.tiles.len() <= MAX_TILES_PER_VIEW);

        let min_vp = compute_viewport(&places, 640, 360, -100).expect("min zoom");
        assert_eq!(min_vp.zoom, MIN_ZOOM);
        let max_vp = compute_viewport(&places, 640, 360, 100).expect("max zoom");
        assert_eq!(max_vp.zoom, MAX_ZOOM);
    }

    #[test]
    fn multiple_places_fit_inside_viewport_with_margin() {
        let places = vec![
            place("Jumeirah Park", Some(25.0422), Some(55.1494)),
            place("Springs Souk", Some(25.0595), Some(55.1972)),
            place("Unlocated", None, None),
        ];
        let vp = compute_viewport(&places, 640, 360, 0).expect("viewport");
        assert_eq!(vp.pins.len(), 2);
        for pin in &vp.pins {
            assert!(pin.in_view, "pin should be in view: {pin:?}");
            assert!((0.1..=0.9).contains(&pin.x_ratio), "pin x ratio: {pin:?}");
            assert!((0.1..=0.9).contains(&pin.y_ratio), "pin y ratio: {pin:?}");
        }
        // Springs Souk is further north and east than Jumeirah Park.
        assert!(vp.pins[1].x_ratio > vp.pins[0].x_ratio);
        assert!(vp.pins[1].y_ratio < vp.pins[0].y_ratio);
    }

    #[test]
    fn antimeridian_uses_shortest_span() {
        let places = vec![
            place("Fiji East", Some(-18.0), Some(179.5)),
            place("Dateline West", Some(-18.0), Some(-179.5)),
        ];
        let vp = compute_viewport(&places, 640, 360, 0).expect("viewport");
        assert!(
            vp.zoom >= 6,
            "should zoom near dateline, not whole world: zoom={}",
            vp.zoom
        );
        assert!(vp.center_lon.abs() > 179.0);
        assert!(vp.pins.iter().all(|pin| pin.in_view));
        assert!(vp.tiles.iter().all(|tile| tile.coord.is_valid()));
    }

    #[test]
    fn overlapping_pins_are_separated_deterministically() {
        let places = vec![
            place("A", Some(25.0422), Some(55.1494)),
            place("B", Some(25.0422), Some(55.1494)),
        ];
        let vp = compute_viewport(&places, 640, 360, 0).expect("viewport");
        assert_eq!(vp.pins.len(), 2);
        let dx = f64::from(vp.pins[0].x_ratio - vp.pins[1].x_ratio) * 640.0;
        let dy = f64::from(vp.pins[0].y_ratio - vp.pins[1].y_ratio) * 360.0;
        assert!(
            dx.hypot(dy) >= 12.0,
            "pins should separate: dx={dx} dy={dy}"
        );
    }

    #[test]
    fn mercator_projection_and_urls_match_spec() {
        let (x, y) = project_mercator(0.0, 0.0);
        assert!((x - 0.5).abs() < 1e-9);
        assert!((y - 0.5).abs() < 1e-9);
        let (_, north_y) = project_mercator(25.2, 55.27);
        let (_, south_y) = project_mercator(-25.2, 55.27);
        assert!(north_y < south_y);

        assert_eq!(
            tile_url(TileCoord {
                z: 13,
                x: 5351,
                y: 3504
            }),
            "https://tile.openstreetmap.org/13/5351/3504.png"
        );
        assert_eq!(
            osm_place_url(25.0422, 55.1494, 16),
            "https://www.openstreetmap.org/?mlat=25.042200&mlon=55.149400#map=16/25.042200/55.149400"
        );
        assert!(TileCoord { z: 1, x: 0, y: 1 }.is_valid());
        assert!(!TileCoord { z: 0, x: 0, y: 0 }.is_valid());
        assert!(!TileCoord { z: 1, x: 2, y: 0 }.is_valid());
        assert!(!TileCoord { z: 19, x: 0, y: 0 }.is_valid());
    }

    #[test]
    fn dark_mode_transform_darkens_light_tiles_and_keeps_water_blueish() {
        // Pure white background becomes dark charcoal.
        let (wr, wg, wb) = dark_mode_tile_pixel(242, 239, 233);
        assert!(
            wr < 60 && wg < 60 && wb < 60,
            "land should be dark: ({wr}, {wg}, {wb})"
        );
        // OSM water blue stays blue-leaning and darker than daylight.
        let (r, g, b) = dark_mode_tile_pixel(170, 211, 223);
        assert!(
            b >= r && b >= g,
            "water should stay cool/blue: ({r}, {g}, {b})"
        );
    }
}
