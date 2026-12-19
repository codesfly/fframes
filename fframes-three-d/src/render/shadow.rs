//! Shadow maps of directional lights. Each is an orthographic depth map around the shadow
//! casters, read with a smooth percentage closer filter.

use glam::{Mat4, Vec3};
use rayon::prelude::*;

use super::prepare::{World, WorldTri};
use crate::Shadow;
use crate::material::Shading;
use crate::math::Aabb;

/// The view of the light on the box that receives shadows.
pub(crate) struct ShadowFit {
    pub view_proj: Mat4,
    /// The world size of one texel.
    pub texel_world: f32,
    /// The depth units in a world distance of one texel.
    pub depth_per_texel: f32,
}

/// An orthographic light camera around `bounds` that looks along `direction`. The map has
/// `size` x `size` texels.
///
/// The map stays still in the world while the box moves, so that shadow edges do not crawl
/// when the box follows the camera: the light view turns about the world
/// origin and does not move with the box, the extent grows in steps of 1/64 of a power of
/// two, and the edges of the map are on whole texels of the world grid.
///
/// When `receivers` is non-empty (used for automatic fitting when [`Shadow::bounds`] is
/// `None`), the far plane extends past `bounds` to include every receiver overlapping the
/// fitted light-space XY column without widening `extent` and losing texel density.
pub(crate) fn fit<'a>(
    direction: Vec3,
    bounds: &Aabb,
    receivers: impl IntoIterator<Item = &'a Aabb>,
    size: usize,
    settings: &Shadow,
) -> ShadowFit {
    let radius = (bounds.size().length() * 0.5).max(1e-3);
    let up = if direction.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    // Only a turn: light space has the world origin at its origin, so its X and Y keep the
    // precision of the world positions.
    let view = Mat4::look_at_rh(Vec3::ZERO, direction, up);
    let light_bounds = bounds.transformed(&view);
    let span = light_bounds.size().truncate().max_element();
    let base_pad = span * 0.02 + 1e-3;
    let pad = if settings.bounds.is_none() {
        let filter_pad = match settings.softness_world {
            Some(world) => world.max(0.0) * 1.1,
            None => (settings.softness.max(0.0) * span) / (size as f32).max(1.0),
        };
        base_pad.max(filter_pad)
    } else {
        base_pad
    };
    let (min, max) = (light_bounds.min, light_bounds.max);
    let extent = quantize_up((max.x - min.x).max(max.y - min.y) + pad * 2.0);
    let texel_world = extent / size as f32;
    let snap = |v: f32| (v / texel_world).floor() * texel_world;
    let left = snap(f32::midpoint(min.x, max.x) - extent * 0.5);
    let bottom = snap(f32::midpoint(min.y, max.y) - extent * 0.5);
    let mut min_z = min.z;
    for receiver in receivers {
        if let Some(z) = min_z_in_column(
            receiver,
            &view,
            left,
            left + extent,
            bottom,
            bottom + extent,
        ) {
            min_z = min_z.min(z);
        }
    }
    // Casters outside explicit bounds can be between the light and the box. The depth
    // range moves in steps too, so that the depth of a still caster does not change.
    let depth_step = extent / 16.0;
    let near = ((-max.z - radius * 4.0) / depth_step).floor() * depth_step;
    let far = ((-min_z + pad) / depth_step).ceil() * depth_step;
    let projection = Mat4::orthographic_rh(left, left + extent, bottom, bottom + extent, near, far);
    ShadowFit {
        view_proj: projection * view,
        texel_world,
        depth_per_texel: texel_world / (far - near).max(1e-6),
    }
}

/// Minimum light-space `z` of a world-space `aabb` inside `[min_x, max_x] x [min_y, max_y]`,
/// or `None` when the box does not overlap that column.
fn min_z_in_column(
    aabb: &Aabb,
    view: &Mat4,
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
) -> Option<f32> {
    if aabb.is_empty() {
        return None;
    }
    let corners = aabb.corners().map(|c| view.transform_point3(c));
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for c in corners {
        lo = lo.min(c);
        hi = hi.max(c);
    }
    if hi.x < min_x || lo.x > max_x || hi.y < min_y || lo.y > max_y {
        return None;
    }
    if lo.x >= min_x && hi.x <= max_x && lo.y >= min_y && hi.y <= max_y {
        return Some(lo.z);
    }
    const FACES: [[usize; 4]; 6] = [
        [0, 1, 3, 2],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 3, 7, 6],
        [0, 2, 6, 4],
        [1, 3, 7, 5],
    ];
    let mut best = f32::INFINITY;
    for face in FACES {
        let mut poly = [Vec3::ZERO; 8];
        let mut len = 4usize;
        for (i, &ci) in face.iter().enumerate() {
            poly[i] = corners[ci];
        }
        len = clip_polygon(&mut poly, len, |p| p.x - min_x);
        len = clip_polygon(&mut poly, len, |p| max_x - p.x);
        len = clip_polygon(&mut poly, len, |p| p.y - min_y);
        len = clip_polygon(&mut poly, len, |p| max_y - p.y);
        for p in &poly[..len] {
            best = best.min(p.z);
        }
    }
    best.is_finite().then_some(best)
}

/// Clips a convex polygon in place to the half-space `signed_dist(p) >= 0`.
fn clip_polygon(poly: &mut [Vec3; 8], len: usize, signed_dist: impl Fn(Vec3) -> f32) -> usize {
    if len == 0 {
        return 0;
    }
    let mut out = [Vec3::ZERO; 8];
    let mut out_len = 0usize;
    let mut prev = poly[len - 1];
    let mut prev_d = signed_dist(prev);
    for &curr in &poly[..len] {
        let curr_d = signed_dist(curr);
        let prev_in = prev_d >= 0.0;
        let curr_in = curr_d >= 0.0;
        if prev_in != curr_in && out_len < out.len() {
            let t = prev_d / (prev_d - curr_d);
            out[out_len] = prev.lerp(curr, t);
            out_len += 1;
        }
        if curr_in && out_len < out.len() {
            out[out_len] = curr;
            out_len += 1;
        }
        prev = curr;
        prev_d = curr_d;
    }
    poly[..out_len].copy_from_slice(&out[..out_len]);
    out_len
}

/// Rounds `v` up to a multiple of 1/64 of the power of two below it.
fn quantize_up(v: f32) -> f32 {
    let step = v.max(1e-6).log2().floor().exp2() / 64.0;
    (v / step).ceil() * step
}

/// The shadow of a directional light.
pub(crate) struct ShadowMap {
    size: usize,
    /// The nearest caster depth of each texel, row major.
    depth: Vec<f32>,
    fit: ShadowFit,
    softness: f32,
    strength: f32,
    bias: f32,
}

/// The rows of the map that one task rasterizes.
const BAND: usize = 16;

impl ShadowMap {
    /// Rasterizes the shadow casters of `world` as the light along `direction` sees them.
    /// `None` when nothing casts a shadow.
    pub(crate) fn build(direction: Vec3, settings: &Shadow, world: &World) -> Option<Self> {
        let casts = |tri: &&WorldTri| {
            let draw = &world.draws[tri.draw as usize];
            draw.cast_shadow && draw.material.casts_shadow()
        };
        let casters = || world.tris.iter().filter(casts);
        let (bounds, receivers) = if let Some(bounds) = settings.bounds {
            (bounds, Vec::new())
        } else {
            let mut receivers = vec![Aabb::EMPTY; world.draws.len()];
            let mut casters_bounds = Aabb::EMPTY;
            for tri in &world.tris {
                let draw = &world.draws[tri.draw as usize];
                let casts_tri = draw.cast_shadow && draw.material.casts_shadow();
                let receives_tri =
                    draw.receive_shadow || draw.material.shading == Shading::ShadowCatcher;
                if !casts_tri && !receives_tri {
                    continue;
                }
                let tri_bounds = Aabb::from_points(tri.v.map(|v| world.streams.pos[v as usize]));
                if casts_tri {
                    casters_bounds = casters_bounds.union(tri_bounds);
                }
                if receives_tri {
                    receivers[tri.draw as usize] = receivers[tri.draw as usize].union(tri_bounds);
                }
            }
            (casters_bounds, receivers)
        };
        if bounds.is_empty() {
            return None;
        }

        let size = settings.map_size.clamp(64, 8192) as usize;
        let fit = fit(direction, &bounds, &receivers, size, settings);

        // the casters in map space
        struct MapTri {
            x: [f32; 3],
            y: [f32; 3],
            z: [f32; 3],
            y0: usize,
            y1: usize,
        }
        let s = size as f32;
        let map_tris: Vec<MapTri> = casters()
            .filter_map(|tri| {
                let p = tri
                    .v
                    .map(|v| fit.view_proj.project_point3(world.streams.pos[v as usize]));
                let x = p.map(|p| (p.x * 0.5 + 0.5) * s);
                let y = p.map(|p| (0.5 - p.y * 0.5) * s);
                // A caster beyond the near plane, between the light and the box, still
                // throws its shadow: its depth clamps to the near plane in each texel, as
                // on the GPU. A caster beyond the far plane is behind every receiver.
                let z = p.map(|p| p.z);
                let y0 = y[0].min(y[1]).min(y[2]).floor().max(0.0) as usize;
                let y1 = (y[0].max(y[1]).max(y[2]).ceil().max(0.0) as usize).min(size);
                let x0 = x[0].min(x[1]).min(x[2]);
                let x1 = x[0].max(x[1]).max(x[2]);
                let in_depth = z.iter().any(|&z| z <= 1.0);
                (y0 < y1 && x1 >= 0.0 && x0 < s && in_depth).then_some(MapTri { x, y, z, y0, y1 })
            })
            .collect();

        let bands = size.div_ceil(BAND);
        let mut bins: Vec<Vec<u32>> = vec![Vec::new(); bands];
        for (i, t) in map_tris.iter().enumerate() {
            for band in t.y0 / BAND..t.y1.div_ceil(BAND).min(bands) {
                bins[band].push(i as u32);
            }
        }

        let mut depth = vec![1.0f32; size * size];
        depth
            .par_chunks_mut(size * BAND)
            .enumerate()
            .for_each(|(band, rows)| {
                let row0 = band * BAND;
                for &ti in &bins[band] {
                    let t = &map_tris[ti as usize];
                    let area = (t.x[1] - t.x[0]) * (t.y[2] - t.y[0])
                        - (t.y[1] - t.y[0]) * (t.x[2] - t.x[0]);
                    if area.abs() < 1e-12 {
                        continue;
                    }
                    let inv = 1.0 / area;
                    let edge = |i: usize, px: f32, py: f32| {
                        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                        ((t.x[k] - t.x[j]) * (py - t.y[j]) - (t.y[k] - t.y[j]) * (px - t.x[j]))
                            * inv
                    };
                    let x_min = t.x[0].min(t.x[1]).min(t.x[2]);
                    let x_max = t.x[0].max(t.x[1]).max(t.x[2]);
                    for y in t.y0.max(row0)..t.y1.min(row0 + rows.len() / size) {
                        let py = y as f32 + 0.5;
                        // The texels between the points where the row crosses the edges. A thin
                        // triangle covers a small part of its bounding box. The test below
                        // decides each texel, so the span has a margin of one texel.
                        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
                        for j in 0..3 {
                            let k = (j + 1) % 3;
                            let dy = t.y[k] - t.y[j];
                            let s = (py - t.y[j]) / dy;
                            if dy.abs() >= 1e-3 && (0.0..=1.0).contains(&s) {
                                let x = t.x[j] + (t.x[k] - t.x[j]) * s;
                                lo = lo.min(x);
                                hi = hi.max(x);
                            }
                        }
                        if lo > hi {
                            (lo, hi) = (x_min, x_max);
                        }
                        let x0 = (lo.max(x_min) - 1.0).floor().max(0.0) as usize;
                        let x1 = ((hi.min(x_max) + 1.0).ceil().max(0.0) as usize).min(size);
                        let row = &mut rows[(y - row0) * size..(y - row0 + 1) * size];
                        for (x, d) in row.iter_mut().enumerate().take(x1).skip(x0) {
                            let px = x as f32 + 0.5;
                            let l0 = edge(0, px, py);
                            let l1 = edge(1, px, py);
                            let l2 = 1.0 - l0 - l1;
                            if l0 >= 0.0 && l1 >= 0.0 && l2 >= 0.0 {
                                let z = (l0 * t.z[0] + l1 * t.z[1] + l2 * t.z[2]).max(0.0);
                                if z < *d {
                                    *d = z;
                                }
                            }
                        }
                    }
                }
            });

        let softness = settings.softness_texels(fit.texel_world);
        Some(Self {
            size,
            depth,
            fit,
            softness,
            strength: settings.strength.clamp(0.0, 1.0),
            bias: settings.bias,
        })
    }

    /// How much light reaches `position`: 1 when lit, `1 - strength` in full shadow. The
    /// point moves out along `normal` against shadow acne. It moves farther where the
    /// light grazes the surface (a small `n_dot_l`).
    pub(crate) fn visibility(&self, position: Vec3, normal: Vec3, n_dot_l: f32) -> f32 {
        let offset = normal * self.fit.texel_world * (1.0 + 2.0 * (1.0 - n_dot_l.clamp(0.0, 1.0)));
        let Some((u, v, z)) = self.project(position + offset) else {
            return 1.0;
        };
        let r = self.softness;
        if r <= 0.0 {
            return 1.0 - self.strength * (1.0 - self.tap(u, v, z));
        }
        // For narrow filters, check the corners first so fully lit or fully shadowed areas
        // skip the inner taps. Wide filters (for example from `softness_world`) sample the
        // full 4x4 grid so thin casters between the corners are not missed.
        let lit = if r <= 2.0 {
            let corners = self.tap(u - r, v - r, z)
                + self.tap(u + r, v - r, z)
                + self.tap(u - r, v + r, z)
                + self.tap(u + r, v + r, z);
            if corners == 0.0 || corners == 4.0 {
                corners / 4.0
            } else {
                self.pcf_4x4(u, v, z, r)
            }
        } else {
            self.pcf_4x4(u, v, z, r)
        };
        1.0 - self.strength * (1.0 - lit)
    }

    fn pcf_4x4(&self, u: f32, v: f32, z: f32, r: f32) -> f32 {
        let mut sum = 0.0;
        for j in 0..4 {
            for i in 0..4 {
                let du = (i as f32 - 1.5) / 1.5 * r;
                let dv = (j as f32 - 1.5) / 1.5 * r;
                sum += self.tap(u + du, v + dv, z);
            }
        }
        sum / 16.0
    }

    /// The texel position and the biased depth of `position` in the map. `None` outside
    /// the map.
    fn project(&self, position: Vec3) -> Option<(f32, f32, f32)> {
        let p = self.fit.view_proj.project_point3(position);
        let s = self.size as f32;
        let u = (p.x * 0.5 + 0.5) * s - 0.5;
        let v = (0.5 - p.y * 0.5) * s - 0.5;
        ((0.0..s).contains(&u) && (0.0..s).contains(&v) && p.z <= 1.0).then_some((
            u,
            v,
            p.z - self.bias * self.fit.depth_per_texel,
        ))
    }

    /// The bilinear depth comparison at the texel position `u`, `v`: 1 when `z` is lit.
    #[inline]
    fn tap(&self, u: f32, v: f32, z: f32) -> f32 {
        let max = self.size as i32 - 1;
        let x0 = u.floor();
        let y0 = v.floor();
        let (fx, fy) = (u - x0, v - y0);
        let xi = (x0 as i32).clamp(0, max) as usize;
        let yi = (y0 as i32).clamp(0, max) as usize;
        let xi1 = (x0 as i32 + 1).clamp(0, max) as usize;
        let yi1 = (y0 as i32 + 1).clamp(0, max) as usize;
        let lit = |x: usize, y: usize| {
            if z <= self.depth[y * self.size + x] {
                1.0
            } else {
                0.0
            }
        };
        let top = lit(xi, yi) * (1.0 - fx) + lit(xi1, yi) * fx;
        let bottom = lit(xi, yi1) * (1.0 - fx) + lit(xi1, yi1) * fx;
        top * (1.0 - fy) + bottom * fy
    }
}
