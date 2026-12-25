//! `OreFeature` and `ScatteredOreFeature`.

use super::super::data::{block_state, f32_of, i32_of};
use super::super::level::{HeightmapKind, Rand, WorldGenLevel, off};
use super::super::noise::{floor, lerp};
use super::config::RuleTest;
use crate::blocks;
use crate::placement::mth_sin;
use crate::vredstone::{Dir, rel};
use atomic_protocol::types::BlockPos;
use serde_json::Value;

/// `OreConfiguration`.
pub struct Ore {
    size: i32,
    discard: f32,
    targets: Vec<(RuleTest, u16)>,
}

impl Ore {
    pub fn parse(c: &'static Value) -> Self {
        Ore {
            size: i32_of(&c["size"]),
            discard: f32_of(&c["discard_chance_on_air_exposure"]),
            targets: c["targets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| (RuleTest::parse(&t["target"]), block_state(&t["state"])))
                .collect(),
        }
    }

    fn try_place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let s = l.get_block(p);
        for (t, new) in &self.targets {
            if t.test(s, r) {
                let skip_air_check =
                    self.discard <= 0.0 || (self.discard < 1.0 && r.next_f32() >= self.discard);
                if skip_air_check
                    || !Dir::ALL
                        .iter()
                        .any(|d| blocks::is_air(l.get_block(rel(p, *d))))
                {
                    l.set_block(p, *new, 2);
                    return true;
                }
            }
        }
        false
    }

    pub fn place(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let f = (r.next_f32() * std::f32::consts::PI) as f64;
        let size = self.size as f32;
        let f1 = size / 8.0;
        let extra = ((size / 16.0 * 2.0 + 1.0) / 2.0).ceil() as i32;
        let (dx, dz) = (f.sin() * f1 as f64, f.cos() * f1 as f64);
        let (x0, x1) = (p.x as f64 + dx, p.x as f64 - dx);
        let (z0, z1) = (p.z as f64 + dz, p.z as f64 - dz);
        let y0 = (p.y + r.next_int(3) - 2) as f64;
        let y1 = (p.y + r.next_int(3) - 2) as f64;
        let c = f1.ceil() as i32;
        let (bx, by, bz) = (p.x - c - extra, p.y - 2 - extra, p.z - c - extra);
        let w = 2 * (c + extra);
        let h = 2 * (2 + extra);
        for x in bx..=bx + w {
            for z in bz..=bz + w {
                if by <= l.height(HeightmapKind::OceanFloorWg, x, z) {
                    return self.fill(l, r, [x0, x1, z0, z1, y0, y1], (bx, by, bz), w, h);
                }
            }
        }
        false
    }

    fn fill(
        &self,
        l: &mut dyn WorldGenLevel,
        r: Rand,
        e: [f64; 6],
        b: (i32, i32, i32),
        w: i32,
        h: i32,
    ) -> bool {
        let n = self.size as usize;
        let mut seen = vec![0u64; ((w * h * w) as usize >> 6) + 1];
        let mut balls: Vec<[f64; 4]> = Vec::with_capacity(n);
        for i in 0..n {
            let f = i as f32 / n as f32;
            let t = f as f64;
            let d3 = r.next_f64() * n as f64 / 16.0;
            let rad = ((mth_sin(std::f32::consts::PI * f) + 1.0) as f64 * d3 + 1.0) / 2.0;
            balls.push([
                lerp(t, e[0], e[1]),
                lerp(t, e[4], e[5]),
                lerp(t, e[2], e[3]),
                rad,
            ]);
        }
        for i in 0..n.saturating_sub(1) {
            if balls[i][3] <= 0.0 {
                continue;
            }
            for j in i + 1..n {
                if balls[j][3] <= 0.0 {
                    continue;
                }
                let d: [f64; 4] = std::array::from_fn(|k| balls[i][k] - balls[j][k]);
                if d[3] * d[3] > d[0] * d[0] + d[1] * d[1] + d[2] * d[2] {
                    if d[3] > 0.0 {
                        balls[j][3] = -1.0;
                    } else {
                        balls[i][3] = -1.0;
                    }
                }
            }
        }
        let mut placed = 0;
        for [cx, cy, cz, d] in balls {
            if d < 0.0 {
                continue;
            }
            let x_lo = floor(cx - d).max(b.0);
            let y_lo = floor(cy - d).max(b.1);
            let z_lo = floor(cz - d).max(b.2);
            let x_hi = floor(cx + d).max(x_lo);
            let y_hi = floor(cy + d).max(y_lo);
            let z_hi = floor(cz + d).max(z_lo);
            for x in x_lo..=x_hi {
                let dx = (x as f64 + 0.5 - cx) / d;
                if dx * dx >= 1.0 {
                    continue;
                }
                for y in y_lo..=y_hi {
                    let dy = (y as f64 + 0.5 - cy) / d;
                    if dx * dx + dy * dy >= 1.0 {
                        continue;
                    }
                    for z in z_lo..=z_hi {
                        let dz = (z as f64 + 0.5 - cz) / d;
                        if dx * dx + dy * dy + dz * dz >= 1.0 || y < l.min_y() || y > l.max_y() {
                            continue;
                        }
                        let i = (x - b.0 + (y - b.1) * w + (z - b.2) * w * h) as usize;
                        if i >> 6 >= seen.len() {
                            seen.resize((i >> 6) + 1, 0);
                        }
                        if seen[i >> 6] >> (i & 63) & 1 != 0 {
                            continue;
                        }
                        seen[i >> 6] |= 1 << (i & 63);
                        let p = BlockPos::new(x, y, z);
                        if l.can_write(p) && self.try_place(l, r, p) {
                            placed += 1;
                        }
                    }
                }
            }
        }
        placed > 0
    }

    pub fn place_scattered(&self, l: &mut dyn WorldGenLevel, r: Rand, p: BlockPos) -> bool {
        let n = r.next_int(self.size + 1);
        for i in 0..n {
            let m = i.min(7) as f32;
            // Math.round(float)
            let mut o = || {
                let a = r.next_f32();
                ((a - r.next_f32()) * m + 0.5).floor() as i32
            };
            let (x, y, z) = (o(), o(), o());
            self.try_place(l, r, off(p, x, y, z));
        }
        true
    }
}
