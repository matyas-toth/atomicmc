//! `Beardifier`: terrain density added around structures.

use super::super::noise::clamped_map;
use super::super::noise_chunk::Beard;
use super::super::template::BoundingBox;
use super::{Adapt, References};
use std::sync::OnceLock;

struct Rigid {
    bb: BoundingBox,
    adapt: Adapt,
    /// `minY + groundLevelDelta`
    ground: i32,
}

/// Pieces and junctions close to one chunk.
pub struct Beardifier {
    rigids: Vec<Rigid>,
    /// `(x, ground y, z)`
    junctions: Vec<(i32, i32, i32)>,
    /// No contribution outside these heights.
    y: (i32, i32),
}

impl Beardifier {
    /// `forStructuresInChunk`.
    pub fn new(refs: &References, cx: i32, cz: i32) -> Self {
        let (x0, z0) = (cx * 16, cz * 16);
        let mut b = Beardifier {
            rigids: Vec::new(),
            junctions: Vec::new(),
            y: (i32::MAX, i32::MIN),
        };
        for (def, starts) in refs {
            if def.adapt == Adapt::None {
                continue;
            }
            for piece in starts.iter().flat_map(|s| &s.pieces) {
                if !piece
                    .bb
                    .intersects_xz(x0 - 12, z0 - 12, x0 + 15 + 12, z0 + 15 + 12)
                {
                    continue;
                }
                match piece.body.pool() {
                    Some(p) => {
                        if p.element.rigid() {
                            b.rigid(piece.bb, def.adapt, p.ground_delta);
                        }
                        for j in &p.junctions {
                            if j.x > x0 - 12 && j.z > z0 - 12 && j.x < x0 + 27 && j.z < z0 + 27 {
                                b.junctions.push((j.x, j.ground_y, j.z));
                                b.y = (b.y.0.min(j.ground_y - 12), b.y.1.max(j.ground_y + 12));
                            }
                        }
                    }
                    None => b.rigid(piece.bb, def.adapt, 0),
                }
            }
        }
        b
    }

    fn rigid(&mut self, bb: BoundingBox, adapt: Adapt, delta: i32) {
        self.y = (self.y.0.min(bb.min.y - 13), self.y.1.max(bb.max.y + 13));
        self.rigids.push(Rigid {
            bb,
            adapt,
            ground: bb.min.y + delta,
        });
    }
}

impl Beard for Beardifier {
    fn is_empty(&self) -> bool {
        self.rigids.is_empty() && self.junctions.is_empty()
    }

    fn density(&self, x: i32, y: i32, z: i32) -> f64 {
        if y < self.y.0 || y > self.y.1 {
            return 0.0;
        }
        let mut d = 0.0;
        for r in &self.rigids {
            let b = &r.bb;
            let dx = 0.max((b.min.x - x).max(x - b.max.x));
            let dz = 0.max((b.min.z - z).max(z - b.max.z));
            if dx >= 12 || dz >= 12 {
                continue;
            }
            let h = y - r.ground;
            d += match r.adapt {
                Adapt::None => 0.0,
                Adapt::Bury => bury(dx as f64, h as f64 / 2.0, dz as f64),
                Adapt::BeardThin => beard(dx, h, dz, h) * 0.8,
                Adapt::BeardBox => beard(dx, 0.max((r.ground - y).max(y - b.max.y)), dz, h) * 0.8,
                Adapt::Encapsulate => {
                    let dy = 0.max((b.min.y - y).max(y - b.max.y));
                    bury(dx as f64 / 2.0, dy as f64 / 2.0, dz as f64 / 2.0) * 0.8
                }
            };
        }
        for (jx, jy, jz) in &self.junctions {
            let h = y - jy;
            d += beard(x - jx, h, z - jz, h) * 0.4;
        }
        d
    }
}

/// `getBuryContribution`.
fn bury(x: f64, y: f64, z: f64) -> f64 {
    clamped_map((x * x + y * y + z * z).sqrt(), 0.0, 6.0, 1.0, 0.0)
}

/// `getBeardContribution`.
fn beard(x: i32, y: i32, z: i32, height: i32) -> f64 {
    static KERNEL: OnceLock<Vec<f32>> = OnceLock::new();
    let k = KERNEL.get_or_init(|| {
        let mut v = Vec::with_capacity(24 * 24 * 24);
        for i in 0..24 {
            for j in 0..24 {
                for l in 0..24 {
                    let (x, y, z) = ((j - 12) as f64, (l - 12) as f64 + 0.5, (i - 12) as f64);
                    v.push(std::f64::consts::E.powf(-(x * x + y * y + z * z) / 16.0) as f32);
                }
            }
        }
        v
    });
    let (i, j, l) = (x + 12, y + 12, z + 12);
    if !(0..24).contains(&i) || !(0..24).contains(&j) || !(0..24).contains(&l) {
        return 0.0;
    }
    let h = height as f64 + 0.5;
    let sq = (x * x) as f64 + h * h + (z * z) as f64;
    -h * fast_inv_sqrt(sq / 2.0) / 2.0 * k[((l * 24 + i) * 24 + j) as usize] as f64
}

/// `Mth.fastInvSqrt(double)`.
fn fast_inv_sqrt(x: f64) -> f64 {
    let half = 0.5 * x;
    let v = f64::from_bits((6_910_469_410_427_058_090i64 - (x.to_bits() as i64 >> 1)) as u64);
    v * (1.5 - half * v * v)
}
