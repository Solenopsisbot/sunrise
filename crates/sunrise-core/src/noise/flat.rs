//! Unboxed, doubled-permutation Perlin octave representation and 4-wide SoA
//! volume/shifted-noise kernels for HYPERION.
//!
//! All arithmetic preserves strict IEEE-754 non-FMA operation order matching
//! `PerlinNoise::add_to_volume` (for unshifted noise) and `PerlinNoise::get3`
//! (for shifted noise) bit-for-bit (`to_bits()`).

use super::{
    DensityError, DensityVolume, GradientTable, Noise, PERLIN_GRADIENTS, PerlinNoise,
    SmearedPerlinNoise, lerp, smoothstep, wrap,
};
use crate::geometry::floor_i32;

/// Y columns up to this height keep their per-Y tables on the stack (covers
/// full Overworld 384-block and 512-block chunks without heap allocation).
const STACK_Y: usize = 512;
/// Y cell changes per column from which [`CornerTerms`] are tabulated.
const TABULATE_CHANGES: usize = 4;

/// A concrete, unboxed Perlin or smeared-Perlin octave with a doubled
/// permutation table (`perm[i] == perm[i + 256]`) so `+ 1` index steps never
/// need a second `& 255` mask.
#[derive(Clone, Debug)]
pub(crate) struct FlatPerlinOctave {
    pub(crate) offsets: [f64; 3],
    pub(crate) perm: [u8; 512],
    pub(crate) frequency: f64,
    pub(crate) amplitude: f32,
    pub(crate) fudge_y_scale: Option<f64>,
    pub(crate) table_hash: u64,
}

impl FlatPerlinOctave {
    pub(crate) fn from_table(
        table: &GradientTable,
        frequency: f64,
        amplitude: f32,
        fudge_y_scale: Option<f64>,
    ) -> Self {
        let offsets = *table.offsets();
        let src = table.permutations();
        let mut perm = [0u8; 512];
        perm[..256].copy_from_slice(src);
        perm[256..].copy_from_slice(src);
        let table_hash = hash_table(&offsets, src);
        Self {
            offsets,
            perm,
            frequency,
            amplitude,
            fudge_y_scale,
            table_hash,
        }
    }

    pub(crate) fn from_perlin(noise: &PerlinNoise, frequency: f64, amplitude: f32) -> Self {
        Self::from_table(noise.table(), frequency, amplitude, None)
    }

    pub(crate) fn from_smeared(noise: &SmearedPerlinNoise, frequency: f64, amplitude: f32) -> Self {
        Self::from_table(
            noise.table(),
            frequency,
            amplitude,
            Some(noise.fudge_y_scale()),
        )
    }

    /// Exact structural equality of the underlying `GradientTable` (offsets
    /// bit-for-bit + permutation table) so hash collisions can never alias
    /// distinct octaves.
    pub(crate) fn same_table(&self, other: &Self) -> bool {
        self.table_hash == other.table_hash
            && self.offsets.map(f64::to_bits) == other.offsets.map(f64::to_bits)
            && self.perm[..256] == other.perm[..256]
    }

    /// Key identifying an identical unscaled octave evaluation at effective
    /// scales `(eff_xz, eff_y)`.
    pub(crate) fn eval_key(&self, eff_xz: f64, eff_y: f64) -> OctaveEvalKey {
        OctaveEvalKey {
            table_hash: self.table_hash,
            xz_bits: eff_xz.to_bits(),
            y_bits: eff_y.to_bits(),
            fudge_bits: self.fudge_y_scale.map(f64::to_bits),
        }
    }

    #[inline]
    fn gradient_indices_at(&self, p: i32, q: i32, cell_y: i32, cell_z: i32) -> [usize; 8] {
        let py = (p.wrapping_add(cell_y) & 255) as usize;
        let lower = i32::from(self.perm[py]);
        let upper = i32::from(self.perm[py + 1]);
        let qy = (q.wrapping_add(cell_y) & 255) as usize;
        let lower_x = i32::from(self.perm[qy]);
        let upper_x = i32::from(self.perm[qy + 1]);

        let z0 = (lower.wrapping_add(cell_z) & 255) as usize;
        let z1 = (lower_x.wrapping_add(cell_z) & 255) as usize;
        let z2 = (upper.wrapping_add(cell_z) & 255) as usize;
        let z3 = (upper_x.wrapping_add(cell_z) & 255) as usize;

        [
            (self.perm[z0] & 15) as usize,
            (self.perm[z1] & 15) as usize,
            (self.perm[z2] & 15) as usize,
            (self.perm[z3] & 15) as usize,
            (self.perm[z0 + 1] & 15) as usize,
            (self.perm[z1 + 1] & 15) as usize,
            (self.perm[z2 + 1] & 15) as usize,
            (self.perm[z3 + 1] & 15) as usize,
        ]
    }

    /// Exact bit-identical equivalent of `PerlinNoise::get3` /
    /// `SmearedPerlinNoise::get3` (using `dot` order `(gx*dx + gy*dy) + gz*dz`).
    #[inline]
    pub(crate) fn sample_point_get3(&self, x: f64, y: f64, z: f64) -> f32 {
        let sx = wrap(x) + self.offsets[0];
        let sy = wrap(y) + self.offsets[1];
        let sz = wrap(z) + self.offsets[2];
        let cx = floor_i32(sx);
        let cy = floor_i32(sy);
        let cz = floor_i32(sz);
        let rx = sx - f64::from(cx);
        let ry = sy - f64::from(cy);
        let rz = sz - f64::from(cz);
        let dx = rx as f32;
        let interp_y = ry as f32;
        let dy = match self.fudge_y_scale {
            Some(scale) => (ry - compute_fudge_y(y, ry, scale)) as f32,
            None => interp_y,
        };
        let dz = rz as f32;
        let ix = (cx & 255) as usize;
        let p = i32::from(self.perm[ix]);
        let q = i32::from(self.perm[ix + 1]);
        let indices = self.gradient_indices_at(p, q, cy, cz);
        let mut values = [0.0_f32; 8];
        for i in 0..8 {
            let g = PERLIN_GRADIENTS[indices[i]];
            let ox = (i & 1) as f32;
            let oy = ((i >> 1) & 1) as f32;
            let oz = ((i >> 2) & 1) as f32;
            values[i] = g[0] * (dx - ox) + g[1] * (dy - oy) + g[2] * (dz - oz);
        }
        lerp3_scalar(smoothstep(dx), smoothstep(interp_y), smoothstep(dz), values)
    }

    /// Exact bit-identical equivalent of `PerlinNoise::get2` /
    /// `SmearedPerlinNoise::get2`.
    #[inline]
    pub(crate) fn sample_point_get2(&self, x: f64, z: f64) -> f32 {
        self.sample_point_get3(wrap(x), 0.0, wrap(z))
    }

    /// Accumulate this octave into `buffer` using vanilla's `add_to_volume`
    /// arithmetic order (`(gx*dx + gz*dz) + gy*dy`), hoisting X-axis prep out
    /// of the Z loop and reusing shared wrapped 1D coordinate tables from
    /// `axis_cache` when provided.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_to_volume_fast(
        &self,
        buffer: &mut [f32],
        volume: DensityVolume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        needed: Option<(&[u64], usize)>,
        axis_cache: Option<&mut AxisWrapCache>,
    ) -> Result<(), DensityError> {
        self.eval_volume_inner::<true>(
            buffer, volume, xz_scale, y_scale, amplitude, needed, axis_cache,
        )
    }

    /// Write raw unscaled Perlin values (`lerp3(...)`, without multiplying by
    /// `amplitude`) into `raw_out` so multiple consumers can accumulate
    /// `dst[i] += amp * raw_out[i]` without recomputing the octave.
    pub(crate) fn sample_raw_volume_fast(
        &self,
        raw_out: &mut [f32],
        volume: DensityVolume,
        xz_scale: f64,
        y_scale: f64,
        needed: Option<(&[u64], usize)>,
        axis_cache: Option<&mut AxisWrapCache>,
    ) -> Result<(), DensityError> {
        self.eval_volume_inner::<false>(raw_out, volume, xz_scale, y_scale, 1.0, needed, axis_cache)
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_volume_inner<const ACCUMULATE: bool>(
        &self,
        buffer: &mut [f32],
        volume: DensityVolume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        needed: Option<(&[u64], usize)>,
        axis_cache: Option<&mut AxisWrapCache>,
    ) -> Result<(), DensityError> {
        if buffer.len() < volume.size() {
            return Err(DensityError::BufferTooShort);
        }
        let [size_x, size_y, _] = volume.sizes();
        match (size_y, size_x) {
            (0..=8, 0..=8) => self.eval_volume_stack_small::<ACCUMULATE>(
                buffer, volume, xz_scale, y_scale, amplitude, needed, axis_cache,
            ),
            (0..=64, 0..=32) => self.eval_volume_stack_medium::<ACCUMULATE>(
                buffer, volume, xz_scale, y_scale, amplitude, needed, axis_cache,
            ),
            (0..=512, 0..=32) => self.eval_volume_stack_large::<ACCUMULATE>(
                buffer, volume, xz_scale, y_scale, amplitude, needed, axis_cache,
            ),
            _ => self.eval_volume_heap::<ACCUMULATE>(
                buffer, volume, xz_scale, y_scale, amplitude, needed, axis_cache,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_volume_stack_small<const ACCUMULATE: bool>(
        &self,
        buffer: &mut [f32],
        volume: DensityVolume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        needed: Option<(&[u64], usize)>,
        axis_cache: Option<&mut AxisWrapCache>,
    ) -> Result<(), DensityError> {
        let [size_x, size_y, _] = volume.sizes();
        let (mut c, mut f, mut o) = ([0_i32; 8], [0.0_f32; 8], [0.0_f32; 8]);
        let (mut dx, mut fx, mut p, mut q) = ([0.0_f32; 8], [0.0_f32; 8], [0_i32; 8], [0_i32; 8]);
        self.eval_volume_with_scratch::<ACCUMULATE>(
            buffer,
            volume,
            xz_scale,
            y_scale,
            amplitude,
            needed,
            axis_cache,
            &mut c[..size_y],
            &mut f[..size_y],
            &mut o[..size_y],
            &mut dx[..size_x],
            &mut fx[..size_x],
            &mut p[..size_x],
            &mut q[..size_x],
        )
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn eval_volume_stack_medium<const ACCUMULATE: bool>(
        &self,
        buffer: &mut [f32],
        volume: DensityVolume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        needed: Option<(&[u64], usize)>,
        axis_cache: Option<&mut AxisWrapCache>,
    ) -> Result<(), DensityError> {
        let [size_x, size_y, _] = volume.sizes();
        let (mut c, mut f, mut o) = ([0_i32; 64], [0.0_f32; 64], [0.0_f32; 64]);
        let (mut dx, mut fx, mut p, mut q) =
            ([0.0_f32; 32], [0.0_f32; 32], [0_i32; 32], [0_i32; 32]);
        self.eval_volume_with_scratch::<ACCUMULATE>(
            buffer,
            volume,
            xz_scale,
            y_scale,
            amplitude,
            needed,
            axis_cache,
            &mut c[..size_y],
            &mut f[..size_y],
            &mut o[..size_y],
            &mut dx[..size_x],
            &mut fx[..size_x],
            &mut p[..size_x],
            &mut q[..size_x],
        )
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn eval_volume_stack_large<const ACCUMULATE: bool>(
        &self,
        buffer: &mut [f32],
        volume: DensityVolume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        needed: Option<(&[u64], usize)>,
        axis_cache: Option<&mut AxisWrapCache>,
    ) -> Result<(), DensityError> {
        let [size_x, size_y, _] = volume.sizes();
        let (mut c, mut f, mut o) = ([0_i32; STACK_Y], [0.0_f32; STACK_Y], [0.0_f32; STACK_Y]);
        let (mut dx, mut fx, mut p, mut q) =
            ([0.0_f32; 32], [0.0_f32; 32], [0_i32; 32], [0_i32; 32]);
        self.eval_volume_with_scratch::<ACCUMULATE>(
            buffer,
            volume,
            xz_scale,
            y_scale,
            amplitude,
            needed,
            axis_cache,
            &mut c[..size_y],
            &mut f[..size_y],
            &mut o[..size_y],
            &mut dx[..size_x],
            &mut fx[..size_x],
            &mut p[..size_x],
            &mut q[..size_x],
        )
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn eval_volume_heap<const ACCUMULATE: bool>(
        &self,
        buffer: &mut [f32],
        volume: DensityVolume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        needed: Option<(&[u64], usize)>,
        axis_cache: Option<&mut AxisWrapCache>,
    ) -> Result<(), DensityError> {
        let [size_x, size_y, _] = volume.sizes();
        let (mut c, mut f, mut o) = (
            vec![0_i32; size_y],
            vec![0.0_f32; size_y],
            vec![0.0_f32; size_y],
        );
        let (mut dx, mut fx, mut p, mut q) = (
            vec![0.0_f32; size_x],
            vec![0.0_f32; size_x],
            vec![0_i32; size_x],
            vec![0_i32; size_x],
        );
        self.eval_volume_with_scratch::<ACCUMULATE>(
            buffer, volume, xz_scale, y_scale, amplitude, needed, axis_cache, &mut c, &mut f,
            &mut o, &mut dx, &mut fx, &mut p, &mut q,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_volume_with_scratch<const ACCUMULATE: bool>(
        &self,
        buffer: &mut [f32],
        volume: DensityVolume,
        xz_scale: f64,
        y_scale: f64,
        amplitude: f32,
        needed: Option<(&[u64], usize)>,
        mut axis_cache: Option<&mut AxisWrapCache>,
        cells: &mut [i32],
        fades: &mut [f32],
        offsets: &mut [f32],
        dxs: &mut [f32],
        fade_xs: &mut [f32],
        ps: &mut [i32],
        qs: &mut [i32],
    ) -> Result<(), DensityError> {
        let [size_x, size_y, size_z] = volume.sizes();
        let needed =
            needed.filter(|(words, wpc)| *wpc > 0 && words.len() >= size_x * size_z * *wpc);

        // 1. Precompute Y-axis cells, fades, and offsets once per volume.
        if let Some(cache) = axis_cache.as_deref_mut() {
            let (input_y, wrapped_y) = cache.get_y(volume, y_scale);
            for y in 0..size_y {
                let shifted_y = wrapped_y[y] + self.offsets[1];
                let cell = floor_i32(shifted_y);
                let dy = shifted_y - f64::from(cell);
                cells[y] = cell;
                fades[y] = smoothstep(dy as f32);
                offsets[y] = match self.fudge_y_scale {
                    Some(scale) => (dy - compute_fudge_y(input_y[y], dy, scale)) as f32,
                    None => dy as f32,
                };
            }
        } else {
            for y in 0..size_y {
                let input_y = f64::from(volume.coordinate(1, y)) * y_scale;
                let shifted_y = wrap(input_y) + self.offsets[1];
                let cell = floor_i32(shifted_y);
                let dy = shifted_y - f64::from(cell);
                cells[y] = cell;
                fades[y] = smoothstep(dy as f32);
                offsets[y] = match self.fudge_y_scale {
                    Some(scale) => (dy - compute_fudge_y(input_y, dy, scale)) as f32,
                    None => dy as f32,
                };
            }
        }
        let (cells, fades, offsets) = (&*cells, &*fades, &*offsets);

        // 2. Hoist X-axis prep (dx, fade_x, p, q) out of the Z loop.
        if let Some(cache) = axis_cache.as_deref_mut() {
            let wrapped_x = cache.get_x(volume, xz_scale);
            for x in 0..size_x {
                let shifted_x = wrapped_x[x] + self.offsets[0];
                let cell_x = floor_i32(shifted_x);
                let dx = (shifted_x - f64::from(cell_x)) as f32;
                let ix = (cell_x & 255) as usize;
                dxs[x] = dx;
                fade_xs[x] = smoothstep(dx);
                ps[x] = i32::from(self.perm[ix]);
                qs[x] = i32::from(self.perm[ix + 1]);
            }
        } else {
            for x in 0..size_x {
                let shifted_x =
                    wrap(f64::from(volume.coordinate(0, x)) * xz_scale) + self.offsets[0];
                let cell_x = floor_i32(shifted_x);
                let dx = (shifted_x - f64::from(cell_x)) as f32;
                let ix = (cell_x & 255) as usize;
                dxs[x] = dx;
                fade_xs[x] = smoothstep(dx);
                ps[x] = i32::from(self.perm[ix]);
                qs[x] = i32::from(self.perm[ix + 1]);
            }
        }
        let (dxs, fade_xs, ps, qs) = (&*dxs, &*fade_xs, &*ps, &*qs);

        // Precompute Z-axis wrapped coordinates (cached or on-the-fly).
        let wrapped_z_slice: Option<&[f64]> = axis_cache.map(|cache| cache.get_z(volume, xz_scale));

        // 3. Fast 2D path when size_y == 1: process 4 X columns side-by-side!
        if size_y == 1 && needed.is_none() {
            let cell_y = cells[0];
            let dy = offsets[0];
            let fade_y = fades[0];
            for z in 0..size_z {
                let wz = match wrapped_z_slice {
                    Some(wz) => wz[z],
                    None => wrap(f64::from(volume.coordinate(2, z)) * xz_scale),
                };
                let shifted_z = wz + self.offsets[2];
                let cell_z = floor_i32(shifted_z);
                let dz = (shifted_z - f64::from(cell_z)) as f32;
                let fade_z = smoothstep(dz);
                let row = &mut buffer[z * size_x..(z + 1) * size_x];
                let mut x = 0;
                while x + 4 <= size_x {
                    let dx4 = [dxs[x], dxs[x + 1], dxs[x + 2], dxs[x + 3]];
                    let fx4 = [fade_xs[x], fade_xs[x + 1], fade_xs[x + 2], fade_xs[x + 3]];
                    let idxs: [[usize; 8]; 4] = std::array::from_fn(|lane| {
                        self.gradient_indices_at(ps[x + lane], qs[x + lane], cell_y, cell_z)
                    });
                    let vals = sample_four_add_volume_order(
                        dx4,
                        [dy; 4],
                        [dz; 4],
                        fx4,
                        [fade_y; 4],
                        [fade_z; 4],
                        idxs,
                    );
                    if ACCUMULATE {
                        for lane in 0..4 {
                            row[x + lane] += amplitude * vals[lane];
                        }
                    } else {
                        row[x..x + 4].copy_from_slice(&vals);
                    }
                    x += 4;
                }
                while x < size_x {
                    let dx = dxs[x];
                    let idxs = self.gradient_indices_at(ps[x], qs[x], cell_y, cell_z);
                    let mut values = [0.0_f32; 8];
                    for i in 0..8 {
                        let g = PERLIN_GRADIENTS[idxs[i]];
                        let xz = g[0] * (dx - (i & 1) as f32) + g[2] * (dz - ((i >> 2) & 1) as f32);
                        values[i] = xz + g[1] * (dy - ((i >> 1) & 1) as f32);
                    }
                    let v = lerp3_scalar(fade_xs[x], fade_y, fade_z, values);
                    if ACCUMULATE {
                        row[x] += amplitude * v;
                    } else {
                        row[x] = v;
                    }
                    x += 1;
                }
            }
            return Ok(());
        }

        // 4. General 3D path with hoisted X tables, doubled perm table, and
        //    arbitrary-height column `needed` bitmasks.
        let changes = cells.windows(2).filter(|pair| pair[0] != pair[1]).count();
        let tabulate = changes >= TABULATE_CHANGES;
        let mut index = 0;
        for z in 0..size_z {
            let wz = match wrapped_z_slice {
                Some(wz) => wz[z],
                None => wrap(f64::from(volume.coordinate(2, z)) * xz_scale),
            };
            let shifted_z = wz + self.offsets[2];
            let cell_z = floor_i32(shifted_z);
            let dz = (shifted_z - f64::from(cell_z)) as f32;
            let fade_z = smoothstep(dz);
            for x in 0..size_x {
                let col_idx = x + z * size_x;
                let col_mask =
                    needed.map(|(words, wpc)| &words[col_idx * wpc..(col_idx + 1) * wpc]);
                if col_mask.is_some_and(|words| words.iter().all(|&w| w == 0)) {
                    index += size_y;
                    continue;
                }
                let dx = dxs[x];
                let fade_x = fade_xs[x];
                let p = ps[x];
                let q = qs[x];
                let terms = tabulate.then(|| CornerTerms::new(dx, dz));
                let mut previous_y = i32::MIN;
                let mut xz_dots = [0.0_f32; 8];
                let mut y_gradients = [0.0_f32; 8];
                let column = &mut buffer[index..index + size_y];
                let mut y = 0;
                while y < size_y {
                    if let Some(words) = col_mask {
                        let word = words[y >> 6];
                        let bit = y & 63;
                        if (word >> bit) & 1 == 0 {
                            let rem = word >> bit;
                            if rem == 0 {
                                // Jump straight to the next 64-Y word boundary.
                                y = ((y >> 6) + 1) << 6;
                            } else {
                                y += rem.trailing_zeros() as usize;
                            }
                            continue;
                        }
                    }
                    let cell = cells[y];
                    if let Some(terms) = terms.as_ref().filter(|_| y + 4 <= size_y) {
                        let block = &cells[y..y + 4];
                        if block.windows(2).all(|pair| pair[0] != pair[1]) {
                            let indices: [[usize; 8]; 4] = std::array::from_fn(|lane| {
                                self.gradient_indices_at(p, q, block[lane], cell_z)
                            });
                            write_four::<ACCUMULATE>(
                                &mut column[y..y + 4],
                                &offsets[y..y + 4],
                                &fades[y..y + 4],
                                |i, lane| terms.get(i, indices[lane][i]),
                                [fade_x, fade_z],
                                amplitude,
                            );
                            y += 4;
                            continue;
                        }
                    }
                    if previous_y != cell {
                        let indices = self.gradient_indices_at(p, q, cell, cell_z);
                        if let Some(terms) = &terms {
                            for i in 0..8 {
                                [xz_dots[i], y_gradients[i]] = terms.get(i, indices[i]);
                            }
                        } else {
                            for i in 0..8 {
                                let g = PERLIN_GRADIENTS[indices[i]];
                                xz_dots[i] = g[0] * (dx - (i & 1) as f32)
                                    + g[2] * (dz - ((i >> 2) & 1) as f32);
                                y_gradients[i] = g[1];
                            }
                        }
                        previous_y = cell;
                    }
                    if y + 4 <= size_y && cells[y + 1..y + 4].iter().all(|&c| c == cell) {
                        write_four::<ACCUMULATE>(
                            &mut column[y..y + 4],
                            &offsets[y..y + 4],
                            &fades[y..y + 4],
                            |i, _| [xz_dots[i], y_gradients[i]],
                            [fade_x, fade_z],
                            amplitude,
                        );
                        y += 4;
                        continue;
                    }
                    let dy = offsets[y];
                    let values = std::array::from_fn(|i| {
                        xz_dots[i] + y_gradients[i] * (dy - ((i >> 1) & 1) as f32)
                    });
                    let v = lerp3_scalar(fade_x, fades[y], fade_z, values);
                    if ACCUMULATE {
                        column[y] += amplitude * v;
                    } else {
                        column[y] = v;
                    }
                    y += 1;
                }
                index += size_y;
            }
        }
        Ok(())
    }
}

/// Identifies an identical unscaled octave evaluation at effective scales.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct OctaveEvalKey {
    pub(crate) table_hash: u64,
    pub(crate) xz_bits: u64,
    pub(crate) y_bits: u64,
    pub(crate) fudge_bits: Option<u64>,
}

/// Flattens a 1-level `Noise` (single `PerlinNoise`, `SmearedPerlinNoise`, or
/// a `NoiseStack` whose layers are concrete Perlin/SmearedPerlin octaves) into
/// unboxed [`FlatPerlinOctave`]s without altering multiplication associativity.
pub(crate) fn flatten_noise(noise: &dyn Noise) -> Option<Box<[FlatPerlinOctave]>> {
    if let Some(perlin) = noise.as_perlin() {
        return Some(vec![FlatPerlinOctave::from_perlin(perlin, 1.0, 1.0)].into_boxed_slice());
    }
    if let Some(smeared) = noise.as_smeared_perlin() {
        return Some(vec![FlatPerlinOctave::from_smeared(smeared, 1.0, 1.0)].into_boxed_slice());
    }
    if let Some(stack) = noise.as_noise_stack()
        && let Some(flat) = stack.flat_octaves()
    {
        return Some(flat.to_vec().into_boxed_slice());
    }
    None
}

/// Per-volume reusable cache of wrapped 1D coordinate arrays keyed by
/// `(axis, scale_bits)`. Eliminates duplicate `f64::from(coord) * scale` and
/// `wrap(...)` work across octaves that share a frequency (e.g. `BlendedNoise`'s
/// 16 `min_limit` + 16 `max_limit` + 8 `main` octaves, and power-of-two
/// `NormalNoise` octaves), reusing inner `Vec<f64>` allocations across volumes.
#[derive(Debug, Default)]
pub(crate) struct AxisWrapCache {
    volume: Option<DensityVolume>,
    x_entries: Vec<(u64, Vec<f64>)>,
    x_used: usize,
    z_entries: Vec<(u64, Vec<f64>)>,
    z_used: usize,
    y_entries: Vec<(u64, Vec<f64>, Vec<f64>)>,
    y_used: usize,
}

impl AxisWrapCache {
    pub(crate) fn reset(&mut self, volume: DensityVolume) {
        if self.volume != Some(volume) {
            self.volume = Some(volume);
            self.x_used = 0;
            self.z_used = 0;
            self.y_used = 0;
        }
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        let mut bytes = 0;
        for (_, v) in &self.x_entries {
            bytes += v.capacity() * size_of::<f64>();
        }
        for (_, v) in &self.z_entries {
            bytes += v.capacity() * size_of::<f64>();
        }
        for (_, inp, wrp) in &self.y_entries {
            bytes += (inp.capacity() + wrp.capacity()) * size_of::<f64>();
        }
        bytes
    }

    pub(crate) fn get_x(&mut self, volume: DensityVolume, scale: f64) -> &[f64] {
        self.reset(volume);
        let key = scale.to_bits();
        if let Some(pos) = self.x_entries[..self.x_used]
            .iter()
            .position(|(k, _)| *k == key)
        {
            return &self.x_entries[pos].1;
        }
        let sx = volume.sizes()[0];
        let idx = self.x_used;
        self.x_used += 1;
        if idx == self.x_entries.len() {
            self.x_entries.push((key, Vec::with_capacity(sx)));
        }
        let (slot_key, buf) = &mut self.x_entries[idx];
        *slot_key = key;
        buf.clear();
        buf.reserve(sx.saturating_sub(buf.capacity()));
        for x in 0..sx {
            buf.push(wrap(f64::from(volume.coordinate(0, x)) * scale));
        }
        &self.x_entries[idx].1
    }

    pub(crate) fn get_z(&mut self, volume: DensityVolume, scale: f64) -> &[f64] {
        self.reset(volume);
        let key = scale.to_bits();
        if let Some(pos) = self.z_entries[..self.z_used]
            .iter()
            .position(|(k, _)| *k == key)
        {
            return &self.z_entries[pos].1;
        }
        let sz = volume.sizes()[2];
        let idx = self.z_used;
        self.z_used += 1;
        if idx == self.z_entries.len() {
            self.z_entries.push((key, Vec::with_capacity(sz)));
        }
        let (slot_key, buf) = &mut self.z_entries[idx];
        *slot_key = key;
        buf.clear();
        buf.reserve(sz.saturating_sub(buf.capacity()));
        for z in 0..sz {
            buf.push(wrap(f64::from(volume.coordinate(2, z)) * scale));
        }
        &self.z_entries[idx].1
    }

    pub(crate) fn get_y(&mut self, volume: DensityVolume, scale: f64) -> (&[f64], &[f64]) {
        self.reset(volume);
        let key = scale.to_bits();
        if let Some(pos) = self.y_entries[..self.y_used]
            .iter()
            .position(|(k, _, _)| *k == key)
        {
            let (_, inp, wrp) = &self.y_entries[pos];
            return (inp, wrp);
        }
        let sy = volume.sizes()[1];
        let idx = self.y_used;
        self.y_used += 1;
        if idx == self.y_entries.len() {
            self.y_entries
                .push((key, Vec::with_capacity(sy), Vec::with_capacity(sy)));
        }
        let (slot_key, inp, wrp) = &mut self.y_entries[idx];
        *slot_key = key;
        inp.clear();
        wrp.clear();
        inp.reserve(sy.saturating_sub(inp.capacity()));
        wrp.reserve(sy.saturating_sub(wrp.capacity()));
        for y in 0..sy {
            let iy = f64::from(volume.coordinate(1, y)) * scale;
            inp.push(iy);
            wrp.push(wrap(iy));
        }
        let (_, inp, wrp) = &self.y_entries[idx];
        (inp, wrp)
    }
}

/// Evaluate a flat octave stack for 2D / fixed-Y `ShiftedNoise` (`shift_y == None`
/// and either `sy == 1` or `y_scale == 0.0` with non-negative Y offsets) in
/// 4-wide SoA SIMD across all octaves in a single register-resident accumulator
/// loop. Matches `NoiseStack::get3` (`(gx*dx + gy*dy) + gz*dz`) bit-for-bit.
pub(crate) fn eval_shifted_2d_soa(
    octaves: &[FlatPerlinOctave],
    dst: &mut [f32],
    volume: DensityVolume,
    xz_scale: f64,
    y_coord: f64,
    shift_x: &[f32],
    shift_x_is_scalar: bool,
    shift_z: &[f32],
    shift_z_is_scalar: bool,
) {
    let [sx, _, sz] = volume.sizes();
    let cols = sx * sz;
    if cols == 0 {
        return;
    }
    if octaves.is_empty() {
        dst[..cols].fill(0.0);
        return;
    }

    // Precompute per-octave Y terms once for the entire 2D plane (stack-backed for <= 32 octaves).
    let mut y_info_stack = [(0_i32, 0.0_f32, 0.0_f32); 32];
    let mut y_info_heap = Vec::new();
    let y_info: &mut [(i32, f32, f32)] = if octaves.len() <= 32 {
        &mut y_info_stack[..octaves.len()]
    } else {
        y_info_heap.resize(octaves.len(), (0, 0.0, 0.0));
        &mut y_info_heap[..]
    };
    for (dst_y, oct) in y_info.iter_mut().zip(octaves) {
        let oy = y_coord * oct.frequency;
        let shifted_y = wrap(oy) + oct.offsets[1];
        let cell_y = floor_i32(shifted_y);
        let ry = shifted_y - f64::from(cell_y);
        let interp_y = ry as f32;
        let dy = match oct.fudge_y_scale {
            Some(scale) => (ry - compute_fudge_y(oy, ry, scale)) as f32,
            None => interp_y,
        };
        let fade_y = smoothstep(interp_y);
        *dst_y = (cell_y, dy, fade_y);
    }
    let y_info = &*y_info;

    // Precompute base_x and base_z for all columns.
    let mut base_x_stack = [0.0_f64; 256];
    let mut base_z_stack = [0.0_f64; 256];
    let mut base_x_heap = Vec::new();
    let mut base_z_heap = Vec::new();
    let (base_x, base_z): (&mut [f64], &mut [f64]) = if cols <= 256 {
        (&mut base_x_stack[..cols], &mut base_z_stack[..cols])
    } else {
        base_x_heap.resize(cols, 0.0);
        base_z_heap.resize(cols, 0.0);
        (&mut base_x_heap[..], &mut base_z_heap[..])
    };
    let mut col = 0;
    for z in 0..sz {
        let bz = f64::from(volume.coordinate(2, z)) * xz_scale;
        for x in 0..sx {
            let bx = f64::from(volume.coordinate(0, x)) * xz_scale;
            let sx_v = if shift_x_is_scalar {
                shift_x[0]
            } else {
                shift_x[col]
            };
            let sz_v = if shift_z_is_scalar {
                shift_z[0]
            } else {
                shift_z[col]
            };
            base_x[col] = bx + f64::from(sx_v);
            base_z[col] = bz + f64::from(sz_v);
            col += 1;
        }
    }

    // Process 4 columns at a time across all octaves in a register accumulator.
    let mut c = 0;
    while c + 4 <= cols {
        let bx4 = [base_x[c], base_x[c + 1], base_x[c + 2], base_x[c + 3]];
        let bz4 = [base_z[c], base_z[c + 1], base_z[c + 2], base_z[c + 3]];
        let mut acc = [0.0_f32; 4];
        for (oct, &(cell_y, dy, fade_y)) in octaves.iter().zip(y_info) {
            let mut dx4 = [0.0_f32; 4];
            let mut dz4 = [0.0_f32; 4];
            let mut fx4 = [0.0_f32; 4];
            let mut fz4 = [0.0_f32; 4];
            let mut idxs = [[0usize; 8]; 4];
            for lane in 0..4 {
                let sx_f = wrap(bx4[lane] * oct.frequency) + oct.offsets[0];
                let sz_f = wrap(bz4[lane] * oct.frequency) + oct.offsets[2];
                let cx = floor_i32(sx_f);
                let cz = floor_i32(sz_f);
                let dx = (sx_f - f64::from(cx)) as f32;
                let dz = (sz_f - f64::from(cz)) as f32;
                dx4[lane] = dx;
                dz4[lane] = dz;
                fx4[lane] = smoothstep(dx);
                fz4[lane] = smoothstep(dz);
                let ix = (cx & 255) as usize;
                let p = i32::from(oct.perm[ix]);
                let q = i32::from(oct.perm[ix + 1]);
                idxs[lane] = oct.gradient_indices_at(p, q, cell_y, cz);
            }
            let vals = sample_four_get3_order(dx4, [dy; 4], dz4, fx4, [fade_y; 4], fz4, idxs);
            for lane in 0..4 {
                acc[lane] += oct.amplitude * vals[lane];
            }
        }
        dst[c..c + 4].copy_from_slice(&acc);
        c += 4;
    }
    while c < cols {
        let bx = base_x[c];
        let bz = base_z[c];
        let mut acc = 0.0_f32;
        for oct in octaves {
            acc += oct.amplitude
                * oct.sample_point_get3(
                    bx * oct.frequency,
                    y_coord * oct.frequency,
                    bz * oct.frequency,
                );
        }
        dst[c] = acc;
        c += 1;
    }
}

/// Evaluate a 3D `ShiftedNoise` where `shift_y == None` and `shift_x`/`shift_z`
/// are Y-invariant (`PlaneXz` or `Scalar`). Hoists column X/Z coordinate math
/// and permutes out of the Y loop and evaluates 4 Ys at a time in exact `get3`
/// dot order (`(gx*dx + gy*dy) + gz*dz`).
pub(crate) fn eval_shifted_column_hoisted_soa(
    octaves: &[FlatPerlinOctave],
    dst: &mut [f32],
    volume: DensityVolume,
    xz_scale: f64,
    y_scale: f64,
    shift_x: &[f32],
    shift_x_is_scalar: bool,
    shift_z: &[f32],
    shift_z_is_scalar: bool,
) {
    let [sx, sy, sz] = volume.sizes();
    let total = sx * sy * sz;
    if total == 0 {
        return;
    }
    dst[..total].fill(0.0);
    if octaves.is_empty() {
        return;
    }

    let mut stack_y = ([0_i32; STACK_Y], [0.0_f32; STACK_Y], [0.0_f32; STACK_Y]);
    let mut heap_y = (Vec::new(), Vec::new(), Vec::new());
    let (cells, dys, fys): (&mut [i32], &mut [f32], &mut [f32]) = if sy <= STACK_Y {
        (
            &mut stack_y.0[..sy],
            &mut stack_y.1[..sy],
            &mut stack_y.2[..sy],
        )
    } else {
        heap_y.0.resize(sy, 0);
        heap_y.1.resize(sy, 0.0);
        heap_y.2.resize(sy, 0.0);
        (&mut heap_y.0[..], &mut heap_y.1[..], &mut heap_y.2[..])
    };

    for oct in octaves {
        for y in 0..sy {
            let input_y = (f64::from(volume.coordinate(1, y)) * y_scale) * oct.frequency;
            let shifted_y = wrap(input_y) + oct.offsets[1];
            let cy = floor_i32(shifted_y);
            let ry = shifted_y - f64::from(cy);
            let interp_y = ry as f32;
            cells[y] = cy;
            fys[y] = smoothstep(interp_y);
            dys[y] = match oct.fudge_y_scale {
                Some(scale) => (ry - compute_fudge_y(input_y, ry, scale)) as f32,
                None => interp_y,
            };
        }
        let mut col = 0;
        for z in 0..sz {
            let bz_base = f64::from(volume.coordinate(2, z)) * xz_scale;
            for x in 0..sx {
                let bx_base = f64::from(volume.coordinate(0, x)) * xz_scale;
                let sx_v = if shift_x_is_scalar {
                    shift_x[0]
                } else {
                    shift_x[col]
                };
                let sz_v = if shift_z_is_scalar {
                    shift_z[0]
                } else {
                    shift_z[col]
                };
                let sx_f = wrap((bx_base + f64::from(sx_v)) * oct.frequency) + oct.offsets[0];
                let sz_f = wrap((bz_base + f64::from(sz_v)) * oct.frequency) + oct.offsets[2];
                let cx = floor_i32(sx_f);
                let cz = floor_i32(sz_f);
                let dx = (sx_f - f64::from(cx)) as f32;
                let dz = (sz_f - f64::from(cz)) as f32;
                let fx = smoothstep(dx);
                let fz = smoothstep(dz);
                let ix = (cx & 255) as usize;
                let p = i32::from(oct.perm[ix]);
                let q = i32::from(oct.perm[ix + 1]);
                let out_col = &mut dst[col * sy..(col + 1) * sy];
                let mut y = 0;
                while y + 4 <= sy {
                    let dy4 = [dys[y], dys[y + 1], dys[y + 2], dys[y + 3]];
                    let fy4 = [fys[y], fys[y + 1], fys[y + 2], fys[y + 3]];
                    let idxs = std::array::from_fn(|lane| {
                        oct.gradient_indices_at(p, q, cells[y + lane], cz)
                    });
                    let vals =
                        sample_four_get3_order([dx; 4], dy4, [dz; 4], [fx; 4], fy4, [fz; 4], idxs);
                    for lane in 0..4 {
                        out_col[y + lane] += oct.amplitude * vals[lane];
                    }
                    y += 4;
                }
                while y < sy {
                    let dy = dys[y];
                    let idxs = oct.gradient_indices_at(p, q, cells[y], cz);
                    let mut values = [0.0_f32; 8];
                    for i in 0..8 {
                        let g = PERLIN_GRADIENTS[idxs[i]];
                        values[i] = g[0] * (dx - (i & 1) as f32)
                            + g[1] * (dy - ((i >> 1) & 1) as f32)
                            + g[2] * (dz - ((i >> 2) & 1) as f32);
                    }
                    out_col[y] += oct.amplitude * lerp3_scalar(fx, fys[y], fz, values);
                    y += 1;
                }
                col += 1;
            }
        }
    }
}

/// Evaluate general 3D `ShiftedNoise` with arbitrary shift domains in 4-wide
/// SoA batches across all octaves in a single accumulator pass.
#[allow(clippy::too_many_arguments)]
pub(crate) fn eval_shifted_3d_soa(
    octaves: &[FlatPerlinOctave],
    dst: &mut [f32],
    volume: DensityVolume,
    xz_scale: f64,
    y_scale: f64,
    get_sx: impl Fn(usize, usize, usize, usize) -> f32,
    get_sy: Option<&dyn Fn(usize, usize, usize, usize) -> f32>,
    get_sz: impl Fn(usize, usize, usize, usize) -> f32,
) {
    let [sx, sy, sz] = volume.sizes();
    let total = sx * sy * sz;
    if total == 0 {
        return;
    }
    if octaves.is_empty() {
        dst[..total].fill(0.0);
        return;
    }
    let mut index = 0;
    for z in 0..sz {
        let bz = f64::from(volume.coordinate(2, z)) * xz_scale;
        for x in 0..sx {
            let bx = f64::from(volume.coordinate(0, x)) * xz_scale;
            let mut y = 0;
            while y + 4 <= sy {
                let mut px4 = [0.0_f64; 4];
                let mut py4 = [0.0_f64; 4];
                let mut pz4 = [0.0_f64; 4];
                for lane in 0..4 {
                    let yi = y + lane;
                    let idx = index + lane;
                    px4[lane] = bx + f64::from(get_sx(x, yi, z, idx));
                    let mut py = f64::from(volume.coordinate(1, yi)) * y_scale;
                    if let Some(sy_fn) = get_sy {
                        py += f64::from(sy_fn(x, yi, z, idx));
                    }
                    py4[lane] = py;
                    pz4[lane] = bz + f64::from(get_sz(x, yi, z, idx));
                }
                let mut acc = [0.0_f32; 4];
                for oct in octaves {
                    let mut dx4 = [0.0_f32; 4];
                    let mut dy4 = [0.0_f32; 4];
                    let mut dz4 = [0.0_f32; 4];
                    let mut fx4 = [0.0_f32; 4];
                    let mut fy4 = [0.0_f32; 4];
                    let mut fz4 = [0.0_f32; 4];
                    let mut idxs = [[0usize; 8]; 4];
                    for lane in 0..4 {
                        let ox = px4[lane] * oct.frequency;
                        let oy = py4[lane] * oct.frequency;
                        let oz = pz4[lane] * oct.frequency;
                        let sx_f = wrap(ox) + oct.offsets[0];
                        let sy_f = wrap(oy) + oct.offsets[1];
                        let sz_f = wrap(oz) + oct.offsets[2];
                        let cx = floor_i32(sx_f);
                        let cy = floor_i32(sy_f);
                        let cz = floor_i32(sz_f);
                        let rx = sx_f - f64::from(cx);
                        let ry = sy_f - f64::from(cy);
                        let rz = sz_f - f64::from(cz);
                        let dx = rx as f32;
                        let interp_y = ry as f32;
                        let dy = match oct.fudge_y_scale {
                            Some(scale) => (ry - compute_fudge_y(oy, ry, scale)) as f32,
                            None => interp_y,
                        };
                        let dz = rz as f32;
                        dx4[lane] = dx;
                        dy4[lane] = dy;
                        dz4[lane] = dz;
                        fx4[lane] = smoothstep(dx);
                        fy4[lane] = smoothstep(interp_y);
                        fz4[lane] = smoothstep(dz);
                        let ix = (cx & 255) as usize;
                        let p = i32::from(oct.perm[ix]);
                        let q = i32::from(oct.perm[ix + 1]);
                        idxs[lane] = oct.gradient_indices_at(p, q, cy, cz);
                    }
                    let vals = sample_four_get3_order(dx4, dy4, dz4, fx4, fy4, fz4, idxs);
                    for lane in 0..4 {
                        acc[lane] += oct.amplitude * vals[lane];
                    }
                }
                dst[index..index + 4].copy_from_slice(&acc);
                y += 4;
                index += 4;
            }
            while y < sy {
                let px = bx + f64::from(get_sx(x, y, z, index));
                let mut py = f64::from(volume.coordinate(1, y)) * y_scale;
                if let Some(sy_fn) = get_sy {
                    py += f64::from(sy_fn(x, y, z, index));
                }
                let pz = bz + f64::from(get_sz(x, y, z, index));
                let mut acc = 0.0_f32;
                for oct in octaves {
                    acc += oct.amplitude
                        * oct.sample_point_get3(
                            px * oct.frequency,
                            py * oct.frequency,
                            pz * oct.frequency,
                        );
                }
                dst[index] = acc;
                y += 1;
                index += 1;
            }
        }
    }
}

#[inline]
fn lerp3_scalar(fx: f32, fy: f32, fz: f32, v: [f32; 8]) -> f32 {
    let x00 = lerp(fx, v[0], v[1]);
    let x10 = lerp(fx, v[2], v[3]);
    let x01 = lerp(fx, v[4], v[5]);
    let x11 = lerp(fx, v[6], v[7]);
    let y0 = lerp(fy, x00, x10);
    let y1 = lerp(fy, x01, x11);
    lerp(fz, y0, y1)
}

#[inline]
fn lerp4(d: [f32; 4], a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0] + d[0] * (b[0] - a[0]),
        a[1] + d[1] * (b[1] - a[1]),
        a[2] + d[2] * (b[2] - a[2]),
        a[3] + d[3] * (b[3] - a[3]),
    ]
}

#[inline]
fn lerp3_four(fx: [f32; 4], fy: [f32; 4], fz: [f32; 4], v: [[f32; 4]; 8]) -> [f32; 4] {
    let x00 = lerp4(fx, v[0], v[1]);
    let x10 = lerp4(fx, v[2], v[3]);
    let x01 = lerp4(fx, v[4], v[5]);
    let x11 = lerp4(fx, v[6], v[7]);
    let y0 = lerp4(fy, x00, x10);
    let y1 = lerp4(fy, x01, x11);
    lerp4(fz, y0, y1)
}

/// 4-wide SoA Perlin corner evaluation in exact `PerlinNoise::get3` order:
/// `(gx * dx + gy * dy) + gz * dz`.
#[inline]
fn sample_four_get3_order(
    dx: [f32; 4],
    dy: [f32; 4],
    dz: [f32; 4],
    fx: [f32; 4],
    fy: [f32; 4],
    fz: [f32; 4],
    indices: [[usize; 8]; 4],
) -> [f32; 4] {
    let dx1 = [dx[0] - 1.0, dx[1] - 1.0, dx[2] - 1.0, dx[3] - 1.0];
    let dy1 = [dy[0] - 1.0, dy[1] - 1.0, dy[2] - 1.0, dy[3] - 1.0];
    let dz1 = [dz[0] - 1.0, dz[1] - 1.0, dz[2] - 1.0, dz[3] - 1.0];
    let values: [[f32; 4]; 8] = std::array::from_fn(|i| {
        let px = if (i & 1) == 0 { dx } else { dx1 };
        let py = if ((i >> 1) & 1) == 0 { dy } else { dy1 };
        let pz = if ((i >> 2) & 1) == 0 { dz } else { dz1 };
        let gx = [
            PERLIN_GRADIENTS[indices[0][i]][0],
            PERLIN_GRADIENTS[indices[1][i]][0],
            PERLIN_GRADIENTS[indices[2][i]][0],
            PERLIN_GRADIENTS[indices[3][i]][0],
        ];
        let gy = [
            PERLIN_GRADIENTS[indices[0][i]][1],
            PERLIN_GRADIENTS[indices[1][i]][1],
            PERLIN_GRADIENTS[indices[2][i]][1],
            PERLIN_GRADIENTS[indices[3][i]][1],
        ];
        let gz = [
            PERLIN_GRADIENTS[indices[0][i]][2],
            PERLIN_GRADIENTS[indices[1][i]][2],
            PERLIN_GRADIENTS[indices[2][i]][2],
            PERLIN_GRADIENTS[indices[3][i]][2],
        ];
        [
            gx[0] * px[0] + gy[0] * py[0] + gz[0] * pz[0],
            gx[1] * px[1] + gy[1] * py[1] + gz[1] * pz[1],
            gx[2] * px[2] + gy[2] * py[2] + gz[2] * pz[2],
            gx[3] * px[3] + gy[3] * py[3] + gz[3] * pz[3],
        ]
    });
    lerp3_four(fx, fy, fz, values)
}

/// 4-wide SoA Perlin corner evaluation in exact `PerlinNoise::add_to_volume`
/// order: `(gx * dx + gz * dz) + gy * dy`.
#[inline]
fn sample_four_add_volume_order(
    dx: [f32; 4],
    dy: [f32; 4],
    dz: [f32; 4],
    fx: [f32; 4],
    fy: [f32; 4],
    fz: [f32; 4],
    indices: [[usize; 8]; 4],
) -> [f32; 4] {
    let dx1 = [dx[0] - 1.0, dx[1] - 1.0, dx[2] - 1.0, dx[3] - 1.0];
    let dy1 = [dy[0] - 1.0, dy[1] - 1.0, dy[2] - 1.0, dy[3] - 1.0];
    let dz1 = [dz[0] - 1.0, dz[1] - 1.0, dz[2] - 1.0, dz[3] - 1.0];
    let values: [[f32; 4]; 8] = std::array::from_fn(|i| {
        let px = if (i & 1) == 0 { dx } else { dx1 };
        let py = if ((i >> 1) & 1) == 0 { dy } else { dy1 };
        let pz = if ((i >> 2) & 1) == 0 { dz } else { dz1 };
        let gx = [
            PERLIN_GRADIENTS[indices[0][i]][0],
            PERLIN_GRADIENTS[indices[1][i]][0],
            PERLIN_GRADIENTS[indices[2][i]][0],
            PERLIN_GRADIENTS[indices[3][i]][0],
        ];
        let gy = [
            PERLIN_GRADIENTS[indices[0][i]][1],
            PERLIN_GRADIENTS[indices[1][i]][1],
            PERLIN_GRADIENTS[indices[2][i]][1],
            PERLIN_GRADIENTS[indices[3][i]][1],
        ];
        let gz = [
            PERLIN_GRADIENTS[indices[0][i]][2],
            PERLIN_GRADIENTS[indices[1][i]][2],
            PERLIN_GRADIENTS[indices[2][i]][2],
            PERLIN_GRADIENTS[indices[3][i]][2],
        ];
        [
            (gx[0] * px[0] + gz[0] * pz[0]) + gy[0] * py[0],
            (gx[1] * px[1] + gz[1] * pz[1]) + gy[1] * py[1],
            (gx[2] * px[2] + gz[2] * pz[2]) + gy[2] * py[2],
            (gx[3] * px[3] + gz[3] * pz[3]) + gy[3] * py[3],
        ]
    });
    lerp3_four(fx, fy, fz, values)
}

#[inline]
fn compute_fudge_y(input_y: f64, relative_y: f64, scale: f64) -> f64 {
    let limited_y = if input_y >= 0.0 && input_y < relative_y {
        input_y
    } else {
        relative_y
    };
    f64::from(floor_i32(limited_y / scale + f64::from(1e-7_f32))) * scale
}

struct CornerTerms([[[f32; 2]; 16]; 4]);

impl CornerTerms {
    fn new(dx: f32, dz: f32) -> Self {
        Self(std::array::from_fn(|corner| {
            std::array::from_fn(|gradient| {
                let [gx, gy, gz] = PERLIN_GRADIENTS[gradient];
                [
                    gx * (dx - (corner & 1) as f32) + gz * (dz - (corner >> 1) as f32),
                    gy,
                ]
            })
        }))
    }

    #[inline]
    fn get(&self, corner: usize, gradient: usize) -> [f32; 2] {
        self.0[(corner & 1) | ((corner >> 1) & 2)][gradient & 15]
    }
}

#[inline]
fn write_four<const ACCUMULATE: bool>(
    out: &mut [f32],
    offsets: &[f32],
    fades: &[f32],
    corner: impl Fn(usize, usize) -> [f32; 2],
    [fade_x, fade_z]: [f32; 2],
    amplitude: f32,
) {
    let dy: [f32; 4] = [offsets[0], offsets[1], offsets[2], offsets[3]];
    let fy: [f32; 4] = [fades[0], fades[1], fades[2], fades[3]];
    let values: [[f32; 4]; 8] = std::array::from_fn(|i| {
        let oy = ((i >> 1) & 1) as f32;
        std::array::from_fn(|lane| {
            let [dot, gradient] = corner(i, lane);
            dot + gradient * (dy[lane] - oy)
        })
    });
    let res = lerp3_four([fade_x; 4], fy, [fade_z; 4], values);
    if ACCUMULATE {
        for lane in 0..4 {
            out[lane] += amplitude * res[lane];
        }
    } else {
        out[..4].copy_from_slice(&res);
    }
}

fn hash_table(offsets: &[f64; 3], perm: &[u8; 256]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &o in offsets {
        h ^= o.to_bits();
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for i in 0..32 {
        let word = u64::from_le_bytes(std::array::from_fn(|k| perm[i * 8 + k]));
        h ^= word;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
