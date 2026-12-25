//! Cave, nether cave and canyon carvers.

use super::data::{self, f32_of, i32_of, strip};
use super::noise::floor;
use super::noise_chunk::NoiseChunk;
use super::proto::Proto;
use super::providers::{FloatP, HeightP};
use super::random::{LegacyRandom, RandomSource, WorldgenRandom};
use super::surface::anchor;
use crate::placement::{mth_cos, mth_sin};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use std::f32::consts::PI;

enum Kind {
    Cave {
        horizontal: FloatP,
        vertical: FloatP,
        floor_level: FloatP,
        nether: bool,
    },
    Canyon {
        rotation: FloatP,
        distance: FloatP,
        thickness: FloatP,
        smoothness: i32,
        radius: FloatP,
        vertical_default: f32,
        vertical_center: f32,
    },
}

pub struct Carver {
    kind: Kind,
    probability: f32,
    y: HeightP,
    y_scale: FloatP,
    lava_level: i32,
    replaceable: Vec<bool>,
    min_y: i32,
    height: i32,
}

impl Carver {
    pub fn parse(name: &str, min_y: i32, height: i32) -> Self {
        let v = data::require(&format!("worldgen/configured_carver/{name}"));
        let c = &v["config"];
        let ty = strip(v["type"].as_str().unwrap());
        let mut replaceable = vec![false; 2048];
        for b in data::holder_set("block", &c["replaceable"]) {
            if let Some(i) = atomic_data::block_id_by_name(b) {
                replaceable[i as usize] = true;
            }
        }
        let kind = if ty == "canyon" {
            let s = &c["shape"];
            Kind::Canyon {
                rotation: FloatP::parse(&c["vertical_rotation"]),
                distance: FloatP::parse(&s["distance_factor"]),
                thickness: FloatP::parse(&s["thickness"]),
                smoothness: i32_of(&s["width_smoothness"]),
                radius: FloatP::parse(&s["horizontal_radius_factor"]),
                vertical_default: f32_of(&s["vertical_radius_default_factor"]),
                vertical_center: f32_of(&s["vertical_radius_center_factor"]),
            }
        } else {
            Kind::Cave {
                horizontal: FloatP::parse(&c["horizontal_radius_multiplier"]),
                vertical: FloatP::parse(&c["vertical_radius_multiplier"]),
                floor_level: FloatP::parse(&c["floor_level"]),
                nether: ty == "nether_cave",
            }
        };
        Carver {
            kind,
            probability: f32_of(&c["probability"]),
            y: HeightP::parse(&c["y"], min_y, height),
            y_scale: FloatP::parse(&c["yScale"]),
            lava_level: anchor(&c["lava_level"], min_y, height),
            replaceable,
            min_y,
            height,
        }
    }

    pub fn is_start(&self, r: &mut WorldgenRandom) -> bool {
        r.next_f32() <= self.probability
    }

    pub fn carve(&self, t: &mut Target, r: &mut WorldgenRandom, from_x: i32, from_z: i32) {
        let range = 7 * 16;
        match &self.kind {
            Kind::Cave {
                horizontal,
                vertical,
                floor_level,
                nether,
            } => {
                let bound = if *nether { 10 } else { 15 };
                let a = r.next_int(bound);
                let b = r.next_int(a + 1);
                let count = r.next_int(b + 1);
                for _ in 0..count {
                    let x = (from_x * 16 + r.next_int(16)) as f64;
                    let y = self.y.sample(r) as f64;
                    let z = (from_z * 16 + r.next_int(16)) as f64;
                    let h = horizontal.sample(r) as f64;
                    let v = vertical.sample(r) as f64;
                    let fl = floor_level.sample(r) as f64;
                    let skip = Skip::Floor(fl);
                    let mut tunnels = 1;
                    if r.next_int(4) == 0 {
                        let ratio = self.y_scale.sample(r) as f64;
                        let radius = 1.0 + r.next_f32() * 6.0;
                        let d = 1.5 + (mth_sin(PI / 2.0) * radius) as f64;
                        self.ellipsoid(t, [x + 1.0, y, z], d, d * ratio, &skip);
                        tunnels += r.next_int(4);
                    }
                    for _ in 0..tunnels {
                        let yaw = r.next_f32() * (PI * 2.0);
                        let pitch = (r.next_f32() - 0.5) / 4.0;
                        let thickness = if *nether {
                            (r.next_f32() * 2.0 + r.next_f32()) * 2.0
                        } else {
                            let mut f = r.next_f32() * 2.0 + r.next_f32();
                            if r.next_int(10) == 0 {
                                f *= r.next_f32() * r.next_f32() * 3.0 + 1.0;
                            }
                            f
                        };
                        let len = range - r.next_int(range / 4);
                        let seed = r.next_i64();
                        let ratio = if *nether { 5.0 } else { 1.0 };
                        self.tunnel(
                            t,
                            seed,
                            [x, y, z],
                            h,
                            v,
                            thickness,
                            yaw,
                            pitch,
                            0,
                            len,
                            ratio,
                            &skip,
                        );
                    }
                }
            }
            Kind::Canyon {
                rotation,
                distance,
                thickness,
                ..
            } => {
                let x = (from_x * 16 + r.next_int(16)) as f64;
                let y = self.y.sample(r) as f64;
                let z = (from_z * 16 + r.next_int(16)) as f64;
                let yaw = r.next_f32() * (PI * 2.0);
                let pitch = rotation.sample(r);
                let ratio = self.y_scale.sample(r) as f64;
                let th = thickness.sample(r);
                let len = (range as f32 * distance.sample(r)) as i32;
                let seed = r.next_i64();
                self.canyon(t, seed, [x, y, z], th, yaw, pitch, len, ratio);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tunnel(
        &self,
        t: &mut Target,
        seed: i64,
        [mut x, mut y, mut z]: [f64; 3],
        h: f64,
        v: f64,
        thickness: f32,
        mut yaw: f32,
        mut pitch: f32,
        from: i32,
        count: i32,
        ratio: f64,
        skip: &Skip,
    ) {
        let mut r = LegacyRandom::new(seed);
        let split = r.next_int(count / 2) + count / 4;
        let steep = r.next_int(6) == 0;
        let (mut f, mut f1) = (0.0f32, 0.0f32);
        for i in from..count {
            let d = 1.5 + (mth_sin(PI * i as f32 / count as f32) * thickness) as f64;
            let d1 = d * ratio;
            let cos = mth_cos(pitch);
            x += (mth_cos(yaw) * cos) as f64;
            y += mth_sin(pitch) as f64;
            z += (mth_sin(yaw) * cos) as f64;
            pitch *= if steep { 0.92 } else { 0.7 };
            pitch += f1 * 0.1;
            yaw += f * 0.1;
            f1 *= 0.9;
            f *= 0.75;
            let (a, b, c) = (r.next_f32(), r.next_f32(), r.next_f32());
            f1 += (a - b) * c * 2.0;
            let (a, b, c) = (r.next_f32(), r.next_f32(), r.next_f32());
            f += (a - b) * c * 4.0;
            if i == split && thickness > 1.0 {
                for side in [-PI / 2.0, PI / 2.0] {
                    let seed = r.next_i64();
                    let th = r.next_f32() * 0.5 + 0.5;
                    self.tunnel(
                        t,
                        seed,
                        [x, y, z],
                        h,
                        v,
                        th,
                        yaw + side,
                        pitch / 3.0,
                        i,
                        count,
                        1.0,
                        skip,
                    );
                }
                return;
            }
            if r.next_int(4) != 0 {
                if !t.can_reach(x, z, i, count, thickness) {
                    return;
                }
                self.ellipsoid(t, [x, y, z], d * h, d1 * v, skip);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn canyon(
        &self,
        t: &mut Target,
        seed: i64,
        [mut x, mut y, mut z]: [f64; 3],
        thickness: f32,
        mut yaw: f32,
        mut pitch: f32,
        count: i32,
        ratio: f64,
    ) {
        let Kind::Canyon {
            smoothness,
            radius,
            vertical_default,
            vertical_center,
            ..
        } = &self.kind
        else {
            return;
        };
        let mut r = LegacyRandom::new(seed);
        let mut widths = Vec::with_capacity(self.height as usize);
        let mut w = 1.0f32;
        for i in 0..self.height {
            if i == 0 || r.next_int(*smoothness) == 0 {
                let a = r.next_f32();
                w = 1.0 + a * r.next_f32();
            }
            widths.push(w * w);
        }
        let skip = Skip::Canyon(widths, self.min_y);
        let (mut f, mut f1) = (0.0f32, 0.0f32);
        for i in 0..count {
            let mut d = 1.5 + (mth_sin(i as f32 * PI / count as f32) * thickness) as f64;
            let mut d1 = d * ratio;
            d *= radius.sample(&mut r) as f64;
            let c = 1.0 - (0.5 - i as f32 / count as f32).abs() * 2.0;
            let vf = vertical_default + vertical_center * c;
            d1 = vf as f64 * d1 * (r.next_f32() * (1.0 - 0.75) + 0.75) as f64;
            let (cos, sin) = (mth_cos(pitch), mth_sin(pitch));
            x += (mth_cos(yaw) * cos) as f64;
            y += sin as f64;
            z += (mth_sin(yaw) * cos) as f64;
            pitch *= 0.7;
            pitch += f1 * 0.05;
            yaw += f * 0.05;
            f1 *= 0.8;
            f *= 0.5;
            let (a, b, c) = (r.next_f32(), r.next_f32(), r.next_f32());
            f1 += (a - b) * c * 2.0;
            let (a, b, c) = (r.next_f32(), r.next_f32(), r.next_f32());
            f += (a - b) * c * 4.0;
            if r.next_int(4) != 0 {
                if !t.can_reach(x, z, i, count, thickness) {
                    return;
                }
                self.ellipsoid(t, [x, y, z], d, d1, &skip);
            }
        }
    }

    /// `WorldCarver.carveEllipsoid`.
    fn ellipsoid(&self, t: &mut Target, [x, y, z]: [f64; 3], hr: f64, vr: f64, skip: &Skip) {
        let (x0, z0) = (t.chunk.cx * 16, t.chunk.cz * 16);
        let reach = 16.0 + hr * 2.0;
        if (x - (x0 + 8) as f64).abs() > reach || (z - (z0 + 8) as f64).abs() > reach {
            return;
        }
        let x_lo = (floor(x - hr) - x0 - 1).max(0);
        let x_hi = (floor(x + hr) - x0).min(15);
        let y_lo = (floor(y - vr) - 1).max(self.min_y + 1);
        let y_hi = (floor(y + vr) + 1).min(self.min_y + self.height - 1 - 7);
        let z_lo = (floor(z - hr) - z0 - 1).max(0);
        let z_hi = (floor(z + hr) - z0).min(15);
        for i in x_lo..=x_hi {
            let bx = x0 + i;
            let dx = (bx as f64 + 0.5 - x) / hr;
            for k in z_lo..=z_hi {
                let bz = z0 + k;
                let dz = (bz as f64 + 0.5 - z) / hr;
                if dx * dx + dz * dz >= 1.0 {
                    continue;
                }
                let mut surface = false;
                for by in (y_lo + 1..=y_hi).rev() {
                    let dy = (by as f64 - 0.5 - y) / vr;
                    if skip.skip(dx, dy, dz, by) || t.chunk.carve_mark(bx, by, bz) {
                        continue;
                    }
                    self.carve_block(t, bx, by, bz, &mut surface);
                }
            }
        }
    }

    fn carve_block(&self, t: &mut Target, x: i32, y: i32, z: i32, surface: &mut bool) {
        let st = t.chunk.get(x, y, z);
        let nether = matches!(self.kind, Kind::Cave { nether: true, .. });
        let replaceable = self.replaceable[atomic_data::state_to_block_id(st) as usize];
        if nether {
            if replaceable {
                t.chunk.set(
                    x,
                    y,
                    z,
                    if y <= self.min_y + 31 {
                        t.lava
                    } else {
                        t.cave_air
                    },
                );
            }
            return;
        }
        if t.grass.contains(&atomic_data::state_to_block_id(st)) {
            *surface = true;
        }
        if !replaceable {
            return;
        }
        let new = if y <= self.lava_level {
            // `aquifer.shouldScheduleFluidUpdate()` keeps its previous value here, as in vanilla.
            t.lava
        } else {
            match t.nc.substance(x, y, z, 0.0) {
                Some(s) => s,
                None => return,
            }
        };
        t.chunk.set(x, y, z, new);
        let fluid = state_bits::fluid_kind(new) != 0;
        if t.nc.schedule_fluid && fluid {
            t.chunk.mark_post_process(x, y, z);
        }
        if *surface && atomic_data::state_to_block_id(t.chunk.get(x, y - 1, z)) == t.dirt {
            let p = BlockPos::new(x, y - 1, z);
            let st = t.nc.st;
            if let Some(s) = st.surface.top_material(t.nc, t.chunk, p, fluid, t.biomes) {
                t.chunk.set(p.x, p.y, p.z, s);
                if state_bits::fluid_kind(s) != 0 {
                    t.chunk.mark_post_process(p.x, p.y, p.z);
                }
            }
        }
    }
}

enum Skip {
    Floor(f64),
    Canyon(Vec<f32>, i32),
}

impl Skip {
    #[inline]
    fn skip(&self, dx: f64, dy: f64, dz: f64, y: i32) -> bool {
        match self {
            Skip::Floor(f) => dy <= *f || dx * dx + dy * dy + dz * dz >= 1.0,
            Skip::Canyon(w, min_y) => {
                (dx * dx + dz * dz) * w[(y - min_y - 1) as usize] as f64 + dy * dy / 6.0 >= 1.0
            }
        }
    }
}

/// Chunk being carved.
pub struct Target<'a, 'b, 'c> {
    pub chunk: &'a mut Proto,
    pub nc: &'a mut NoiseChunk<'b>,
    pub biomes: &'a mut super::surface::BiomeAt<'c>,
    lava: u16,
    cave_air: u16,
    dirt: u16,
    grass: [u16; 2],
}

impl<'a, 'b, 'c> Target<'a, 'b, 'c> {
    pub fn new(
        chunk: &'a mut Proto,
        nc: &'a mut NoiseChunk<'b>,
        biomes: &'a mut super::surface::BiomeAt<'c>,
    ) -> Self {
        let id = |n: &str| atomic_data::block_id_by_name(n).unwrap();
        let st = |n: &str| atomic_data::default_state_by_name(n).unwrap();
        Target {
            chunk,
            nc,
            biomes,
            lava: st("lava"),
            cave_air: st("cave_air"),
            dirt: id("dirt"),
            grass: [id("grass_block"), id("mycelium")],
        }
    }

    /// `WorldCarver.canReach`.
    fn can_reach(&self, x: f64, z: f64, i: i32, count: i32, width: f32) -> bool {
        let dx = x - (self.chunk.cx * 16 + 8) as f64;
        let dz = z - (self.chunk.cz * 16 + 8) as f64;
        let left = (count - i) as f64;
        let reach = (width + 2.0 + 16.0) as f64;
        dx * dx + dz * dz - left * left <= reach * reach
    }
}
