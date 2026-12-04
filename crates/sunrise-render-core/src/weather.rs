//! Compact `32 × 32` weather grid shared between gameplay, native GPU weather, and shader packs.

use alloc::{boxed::Box, vec::Vec};
use bytemuck::{Pod, Zeroable};

use crate::random::{LegacyRandom, RandomSource};

/// Side length of the camera-centered weather grid (`dx, dz in -15..=15` shifted by `+16`).
pub const WEATHER_GRID_SIDE: usize = 32;
/// Total cells in the `32 × 32` weather grid (`1024 × 4 B = 4 KiB`).
pub const WEATHER_GRID_CELLS: usize = WEATHER_GRID_SIDE * WEATHER_GRID_SIDE;
/// Maximum weather radius supported by vanilla's `32 × 32` column-size table.
pub const WEATHER_MAX_RADIUS: i32 = 15;

/// Precipitation kind stored in bits `18..20` of [`WeatherGridCell`].
pub const WEATHER_KIND_NONE: u32 = 0;
pub const WEATHER_KIND_RAIN: u32 = 1;
pub const WEATHER_KIND_SNOW: u32 = 2;

/// Packed 4-byte entry for one column `(cx + dx, cz + dz)` in the `32 × 32` weather grid.
///
/// Bit layout:
/// - `0..5`:   `(bottom_y - cy + 16) as u32` (`1..=30`)
/// - `5..10`:  `(top_y - cy + 16) as u32` (`2..=31`)
/// - `10..18`: raw packed world light (`block_light (4 bits) | (sky_light (4 bits) << 4)`)
/// - `18..20`: `kind` (`0 = None`, `1 = Rain`, `2 = Snow`)
/// - `20..30`: `snow_param_index` (`0..1023`, index into [`WeatherGrid::snow_params`])
/// - `30..32`: reserved (`0`)
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct WeatherGridCell(pub u32);

impl WeatherGridCell {
    pub const EMPTY: Self = Self(0);

    /// Pack an active column whose `bottom_y - cy` and `top_y - cy` lie in `-15..=15`.
    #[inline]
    pub fn pack(bottom_rel: i32, top_rel: i32, raw_light: u8, snow: bool, snow_index: u32) -> Self {
        debug_assert!((-15..=15).contains(&bottom_rel));
        debug_assert!((-15..=15).contains(&top_rel));
        debug_assert!(top_rel > bottom_rel);
        debug_assert!(snow_index < WEATHER_GRID_CELLS as u32);
        let b = ((bottom_rel + 16) as u32) & 0x1F;
        let t = ((top_rel + 16) as u32) & 0x1F;
        let kind = if snow {
            WEATHER_KIND_SNOW
        } else {
            WEATHER_KIND_RAIN
        };
        Self(b | (t << 5) | (u32::from(raw_light) << 10) | (kind << 18) | (snow_index << 20))
    }

    #[inline]
    pub const fn kind(self) -> u32 {
        (self.0 >> 18) & 3
    }

    #[inline]
    pub const fn bottom_rel(self) -> i32 {
        (self.0 & 0x1F) as i32 - 16
    }

    #[inline]
    pub const fn top_rel(self) -> i32 {
        ((self.0 >> 5) & 0x1F) as i32 - 16
    }

    #[inline]
    pub const fn raw_light(self) -> u8 {
        ((self.0 >> 10) & 0xFF) as u8
    }

    #[inline]
    pub const fn snow_index(self) -> u32 {
        (self.0 >> 20) & 0x3FF
    }

    /// Packed entity light (`sky * 16 | (block * 16) << 8`), brightened for snow columns.
    #[inline]
    pub const fn packed_entity_light(self, snow: bool) -> u32 {
        let raw = self.raw_light();
        let block = (raw & 15) as u32;
        let sky = (raw >> 4) as u32;
        let (block, sky) = if snow {
            ((block * 3 + 15) / 4, (sky * 3 + 15) / 4)
        } else {
            (block, sky)
        };
        (sky * 16) | ((block * 16) << 8)
    }

    /// Vanilla `LightCoordsUtil.pack` (`block << 4 | sky << 20`), brightened for snow columns.
    #[inline]
    pub const fn light_coords(self, snow: bool) -> i32 {
        let raw = self.raw_light();
        let block = (raw & 15) as i32;
        let sky = (raw >> 4) as i32;
        let (block, sky) = if snow {
            ((block * 3 + 15) / 4, (sky * 3 + 15) / 4)
        } else {
            (block, sky)
        };
        (block << 4) | (sky << 20)
    }
}

/// Per-snow-column random values that depend on `LegacyRandom::next_gaussian` (`f64` Marsaglia
/// polar). Uploaded only on block-boundary crossings when at least one snow column is active.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct WeatherSnowParam {
    pub u_lo: u32,
    pub u_hi: u32,
    pub v_lo: u32,
    pub v_hi: u32,
    pub drift_u: f32,
    pub drift_v: f32,
}

impl WeatherSnowParam {
    #[inline]
    pub fn new(snow_base: [f64; 2], snow_drift: [f32; 2]) -> Self {
        let [u, v] = snow_base.map(f64::to_bits);
        Self {
            u_lo: u as u32,
            u_hi: (u >> 32) as u32,
            v_lo: v as u32,
            v_hi: (v >> 32) as u32,
            drift_u: snow_drift[0],
            drift_v: snow_drift[1],
        }
    }

    #[inline]
    pub fn bases(self) -> [u32; 4] {
        [self.u_lo, self.u_hi, self.v_lo, self.v_hi]
    }
}

/// Compact `32 × 32` weather column grid centered on the camera's integer block `(cx, cy, cz)`.
///
/// The `cells` grid (4 KiB) and optional `snow_params` are only rebuilt and re-uploaded when the
/// camera crosses a block boundary or surrounding world/light revisions change (`generation`
/// advances). Smooth sub-block camera motion, precipitation `intensity`, and sprite `rects`
/// update every frame without touching the grid.
#[derive(Clone, Debug)]
pub struct WeatherGrid {
    /// Camera integer block coordinates `[cx, cy, cz]` (`camera.floor() as i32`).
    pub origin: [i32; 3],
    /// Exact double-precision camera coordinates `[x, y, z]`.
    pub camera: [f64; 3],
    /// Clamped weather radius (`0..=15`).
    pub radius: i32,
    /// Precipitation intensity (`0.0..=1.0`).
    pub intensity: f32,
    /// Atlas rects `[u0, v0, width, height]` for rain (`[0]`) and snow (`[1]`).
    pub rects: [[f32; 4]; 2],
    /// Monotonic generation bumped only when `cells` or `snow_params` change.
    pub generation: u64,
    /// Active rain column count in `cells`.
    pub rain_count: u32,
    /// Active snow column count in `cells`.
    pub snow_count: u32,
    /// `32 × 32` row-major grid indexed by `(dz + 16) * 32 + (dx + 16)` (4 KiB).
    pub cells: Box<[WeatherGridCell; WEATHER_GRID_CELLS]>,
    /// Snow random parameters indexed by [`WeatherGridCell::snow_index`]. Empty without snow.
    pub snow_params: Vec<WeatherSnowParam>,
}

impl Default for WeatherGrid {
    fn default() -> Self {
        Self {
            origin: [0; 3],
            camera: [0.0; 3],
            radius: 0,
            intensity: 0.0,
            rects: [[0.0; 4]; 2],
            generation: 0,
            rain_count: 0,
            snow_count: 0,
            cells: Box::new([WeatherGridCell::EMPTY; WEATHER_GRID_CELLS]),
            snow_params: Vec::new(),
        }
    }
}

impl WeatherGrid {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.intensity <= 0.0 || (self.rain_count == 0 && self.snow_count == 0)
    }

    #[inline]
    pub fn total_columns(&self) -> u32 {
        self.rain_count + self.snow_count
    }

    /// Grid slot index for relative column `(dx, dz)` where `dx, dz in -15..=15`.
    #[inline]
    pub const fn index(dx: i32, dz: i32) -> usize {
        ((dz + 16) * 32 + (dx + 16)) as usize
    }

    /// Camera sub-block offset `[0.5 - frac_x, -frac_y, 0.5 - frac_z]` computed in `f64` before
    /// narrowing to `f32` so `(dx + offset_x)` stays accurate at large world coordinates.
    #[inline]
    pub fn origin_offset(&self) -> [f32; 3] {
        [
            (0.5 - (self.camera[0] - f64::from(self.origin[0]))) as f32,
            -(self.camera[1] - f64::from(self.origin[1])) as f32,
            (0.5 - (self.camera[2] - f64::from(self.origin[2]))) as f32,
        ]
    }
}

/// Vanilla `WeatherEffectRenderer.extractRenderState` column seed.
#[inline]
pub fn weather_column_seed(x: i32, z: i32) -> i32 {
    (x.wrapping_mul(x)
        .wrapping_mul(3121)
        .wrapping_add(x.wrapping_mul(45_238_971)))
        ^ (z.wrapping_mul(z)
            .wrapping_mul(418_711)
            .wrapping_add(z.wrapping_mul(13761)))
}

/// Exact vanilla `(rain_speed, rain_tick_offset)` for world column `(x, z)`.
#[inline]
pub fn weather_rain_params(x: i32, z: i32) -> (f32, f32) {
    let mut random = LegacyRandom::new(i64::from(weather_column_seed(x, z)));
    let speed = 3.0 + random.next_float();
    let tick_offset = (x
        .wrapping_mul(x)
        .wrapping_mul(3121)
        .wrapping_add(x.wrapping_mul(45_238_971))
        .wrapping_add(z.wrapping_mul(z).wrapping_mul(418_711))
        .wrapping_add(z.wrapping_mul(13761))
        & 255) as f32;
    (speed, tick_offset)
}

/// Vanilla's `32 × 32` table of horizontal column widths (`columnSizeX`, `columnSizeZ`).
/// The camera's own column (`dx == 0, dz == 0`, index `16 * 32 + 16`) divides 0 by 0.
pub fn weather_column_size(index: usize) -> (f32, f32) {
    static SIZES: std::sync::LazyLock<[(f32, f32); WEATHER_GRID_CELLS]> =
        std::sync::LazyLock::new(|| {
            core::array::from_fn(|index| {
                let delta_x = (index % 32) as f32 - 16.0;
                let delta_z = (index / 32) as f32 - 16.0;
                let distance = f64::from(delta_x * delta_x + delta_z * delta_z).sqrt() as f32;
                (-delta_z / distance, delta_x / distance)
            })
        });
    SIZES[index]
}

/// Half-width `(size_x * 0.5, size_z * 0.5)` table for GPU uniform upload (`8 KiB`), with
/// `(0.0, 0.0)` at the degenerate camera column `(16, 16)` so the GPU never reads NaN.
pub fn weather_half_sizes_gpu() -> [[f32; 2]; WEATHER_GRID_CELLS] {
    core::array::from_fn(|index| {
        if index == 16 * 32 + 16 {
            [0.0, 0.0]
        } else {
            let (sx, sz) = weather_column_size(index);
            [sx / 2.0, sz / 2.0]
        }
    })
}
