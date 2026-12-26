//! Random destinations: `RandomPos`, `DefaultRandomPos`, `LandRandomPos`, `AirRandomPos`,
//! `AirAndWaterRandomPos`, `HoverRandomPos`, `GoalUtils` and walk target values.

use super::nav::bottom_center;
use super::Cx;
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use atomic_world::{ChunkPos, Dimension};
use std::f64::consts::{FRAC_PI_2, SQRT_2};

impl Cx<'_> {
    /// `RandomPos.generateRandomDirection`
    fn direction(&mut self, h: i32, v: i32) -> [i32; 3] {
        let r = self.rng();
        let x = r.int(2 * h + 1) - h;
        let y = r.int(2 * v + 1) - v;
        [x, y, r.int(2 * h + 1) - h]
    }

    /// `RandomPos.generateRandomDirectionWithinRadians`
    fn direction_within(&mut self, h: f64, v: i32, up: i32, x: f64, z: f64, max: f64) -> Option<[i32; 3]> {
        let r = self.rng();
        let a = crate::mob::atan2(z, x) - FRAC_PI_2 + (2.0 * r.f32() - 1.0) as f64 * max;
        let d = r.f64().sqrt() * SQRT_2 * h;
        let (dx, dz) = (-d * a.sin(), d * a.cos());
        if dx.abs() > h || dz.abs() > h {
            return None;
        }
        let y = r.int(2 * v + 1) - v + up;
        Some([dx.floor() as i32, y, dz.floor() as i32])
    }

    /// `RandomPos.generateRandomPosTowardDirection` plus the limits every variant checks.
    fn toward(&mut self, range: i32, d: [i32; 3], restricted: bool, stable: bool) -> Option<BlockPos> {
        let (mut x, mut z) = (d[0], d[2]);
        let p = self.pos();
        if let Some((home, _)) = self.m().home() {
            if range > 1 {
                let (a, b) = (self.rng().int(range / 2), self.rng().int(range / 2));
                x += if p[0] > home.x as f64 { -a } else { a };
                z += if p[2] > home.z as f64 { -b } else { b };
            }
        }
        let q = BlockPos::new(
            (x as f64 + p[0]).floor() as i32,
            (d[1] as f64 + p[1]).floor() as i32,
            (z as f64 + p[2]).floor() as i32,
        );
        let ok = (self.dim.min_y()..=self.dim.max_y()).contains(&q.y)
            && !(restricted && !self.within_home(q))
            && self.w().is_ready(ChunkPos::from_block(q.x, q.z))
            && (!stable || self.stable_destination(q));
        ok.then_some(q)
    }

    fn restricted(&self, radius: i32) -> bool {
        self.m().home().is_some_and(|(h, r)| {
            let p = self.pos();
            let d = (h.x as f64 + 0.5 - p[0]).powi(2) + (h.y as f64 + 0.5 - p[1]).powi(2) + (h.z as f64 + 0.5 - p[2]).powi(2);
            d < ((r + radius + 1) as f64).powi(2)
        })
    }

    /// `isWithinHome(pos)`
    pub fn within_home(&self, p: BlockPos) -> bool {
        self.m().home().is_none_or(|(h, r)| {
            let d = (h.x - p.x) as i64 * (h.x - p.x) as i64
                + (h.y - p.y) as i64 * (h.y - p.y) as i64
                + (h.z - p.z) as i64 * (h.z - p.z) as i64;
            d < r as i64 * r as i64
        })
    }

    fn has_malus(&self, p: BlockPos) -> bool {
        self.ai().malus[super::path::static_type(self.w(), p) as usize] != 0.0
    }

    fn is_water_at(&self, p: BlockPos) -> bool {
        state_bits::fluid_kind(self.state(p)) == 1
    }

    /// `RandomPos.generateRandomPos`: the best of ten tries by walk target value.
    fn best(&mut self, f: impl FnMut(&mut Self) -> Option<BlockPos>) -> Option<[f64; 3]> {
        self.best_by(f, |c, p| c.walk_value(p) as f64)
    }

    fn best_by(&mut self, mut f: impl FnMut(&mut Self) -> Option<BlockPos>, value: impl Fn(&Self, BlockPos) -> f64) -> Option<[f64; 3]> {
        let mut best: Option<(f64, BlockPos)> = None;
        for _ in 0..10 {
            if let Some(p) = f(self) {
                let v = value(self, p);
                if best.is_none_or(|b| v > b.0) {
                    best = Some((v, p));
                }
            }
        }
        best.map(|b| bottom_center(b.1))
    }

    /// `DefaultRandomPos.getPos`
    pub fn random_pos(&mut self, radius: i32, v: i32) -> Option<[f64; 3]> {
        let rs = self.restricted(radius);
        self.best(|c| {
            let d = c.direction(radius, v);
            c.toward(radius, d, rs, true).filter(|p| !c.has_malus(*p))
        })
    }

    /// `DefaultRandomPos.getPosTowards`
    pub fn random_pos_towards(&mut self, radius: i32, v: i32, to: [f64; 3], max: f64) -> Option<[f64; 3]> {
        let p = self.pos();
        self.random_pos_dir(radius, v, to[0] - p[0], to[2] - p[2], max)
    }

    /// `DefaultRandomPos.getPosAway`
    pub fn random_pos_away(&mut self, radius: i32, v: i32, from: [f64; 3]) -> Option<[f64; 3]> {
        let p = self.pos();
        self.random_pos_dir(radius, v, p[0] - from[0], p[2] - from[2], FRAC_PI_2)
    }

    fn random_pos_dir(&mut self, radius: i32, v: i32, x: f64, z: f64, max: f64) -> Option<[f64; 3]> {
        let rs = self.restricted(radius);
        self.best(|c| {
            let d = c.direction_within(radius as f64, v, 0, x, z, max)?;
            c.toward(radius, d, rs, true).filter(|p| !c.has_malus(*p))
        })
    }

    /// `LandRandomPos.movePosUpOutOfSolid`
    fn up_out_of_solid(&self, p: BlockPos) -> Option<BlockPos> {
        let mut p = p;
        while p.y <= self.dim.max_y() && state_bits::legacy_solid(self.state(p)) {
            p.y += 1;
        }
        (!self.is_water_at(p) && !self.has_malus(p)).then_some(p)
    }

    /// `LandRandomPos.getPos`
    pub fn land_pos(&mut self, radius: i32, v: i32) -> Option<[f64; 3]> {
        let rs = self.restricted(radius);
        self.best(|c| {
            let d = c.direction(radius, v);
            let p = c.toward(radius, d, rs, true)?;
            c.up_out_of_solid(p)
        })
    }

    /// `LandRandomPos.getPos` with a taste of its own.
    pub fn land_pos_by(&mut self, radius: i32, v: i32, value: impl Fn(&Self, BlockPos) -> f64) -> Option<[f64; 3]> {
        let rs = self.restricted(radius);
        self.best_by(
            |c| {
                let d = c.direction(radius, v);
                let p = c.toward(radius, d, rs, true)?;
                c.up_out_of_solid(p)
            },
            value,
        )
    }

    /// `LandRandomPos.getPosTowards` / `getPosAway`
    pub fn land_pos_dir(&mut self, radius: i32, v: i32, x: f64, z: f64) -> Option<[f64; 3]> {
        let rs = self.restricted(radius);
        self.best(|c| {
            let d = c.direction_within(radius as f64, v, 0, x, z, FRAC_PI_2)?;
            let p = c.toward(radius, d, rs, true)?;
            c.up_out_of_solid(p)
        })
    }

    /// `AirAndWaterRandomPos.getPos`
    pub fn air_water_pos(&mut self, radius: i32, v: i32, up: i32, x: f64, z: f64, max: f64) -> Option<[f64; 3]> {
        let rs = self.restricted(radius);
        self.best(|c| c.air_water_try(radius, v, up, x, z, max, rs))
    }

    #[allow(clippy::too_many_arguments)]
    fn air_water_try(&mut self, radius: i32, v: i32, up: i32, x: f64, z: f64, max: f64, rs: bool) -> Option<BlockPos> {
        let d = self.direction_within(radius as f64, v, up, x, z, max)?;
        let mut p = self.toward(radius, d, rs, false)?;
        while p.y <= self.dim.max_y() && state_bits::legacy_solid(self.state(p)) {
            p.y += 1;
        }
        (!self.has_malus(p)).then_some(p)
    }

    /// `AirRandomPos.getPosTowards`
    pub fn air_pos_towards(&mut self, radius: i32, v: i32, up: i32, to: [f64; 3], max: f64) -> Option<[f64; 3]> {
        let p = self.pos();
        let rs = self.restricted(radius);
        self.best(|c| c.air_water_try(radius, v, up, to[0] - p[0], to[2] - p[2], max, rs).filter(|p| !c.is_water_at(*p)))
    }

    /// `HoverRandomPos.getPos`
    #[allow(clippy::too_many_arguments)]
    pub fn hover_pos(&mut self, radius: i32, v: i32, x: f64, z: f64, max: f64, up: i32, min: i32) -> Option<[f64; 3]> {
        let rs = self.restricted(radius);
        self.best(|c| {
            let d = c.direction_within(radius as f64, v, 0, x, z, max)?;
            let mut p = c.toward(radius, d, rs, false)?;
            // RandomPos.moveUpToAboveSolid(pos, random(up - min + 1) + min, ...)
            let above = c.rng().int(up - min + 1) + min;
            let solid = |c: &Self, p: BlockPos| state_bits::legacy_solid(c.state(p));
            if solid(c, p) {
                while p.y <= c.dim.max_y() && solid(c, p) {
                    p.y += 1;
                }
                let base = p.y;
                while p.y <= c.dim.max_y() && p.y - base < above {
                    p.y += 1;
                    if solid(c, p) {
                        p.y -= 1;
                        break;
                    }
                }
            }
            (!c.is_water_at(p) && !c.has_malus(p)).then_some(p)
        })
    }

    /// `BehaviorUtils.getRandomSwimmablePos`
    pub fn swim_pos(&mut self, radius: i32, v: i32) -> Option<[f64; 3]> {
        let mut p = self.random_pos(radius, v);
        for _ in 0..10 {
            match p {
                Some(q) if !self.is_water_at(BlockPos::new(q[0].floor() as i32, q[1].floor() as i32, q[2].floor() as i32)) => {
                    p = self.random_pos(radius, v);
                }
                _ => break,
            }
        }
        p
    }

    /// `level.getPathfindingCostFromLightLevels(pos)`: brightness of the block minus a half.
    pub fn light_cost(&self, p: BlockPos) -> f32 {
        let (sky, block) = self.w().light_at(p);
        let dark = if self.dim == Dimension::Overworld { crate::tenant::sky_darken_and_angle(self.g).0 } else { 0 };
        let raw = (sky as i32 - dark).max(block as i32).max(0) as f32 / 15.0;
        let ambient = if self.dim == Dimension::TheNether { 0.1 } else { 0.0 };
        let f = raw / (4.0 - 3.0 * raw);
        f + (1.0 - f) * ambient - 0.5
    }

    /// `getWalkTargetValue(pos)`
    pub fn walk_value(&self, p: BlockPos) -> f32 {
        use atomic_data::MobCategory;
        let below = self.state(BlockPos::new(p.x, p.y - 1, p.z));
        let below_name = atomic_data::block_def_for_state(below).name;
        let water = |q: BlockPos| self.is_water_at(q);
        match self.name() {
            "guardian" | "elder_guardian" if water(p) => 10.0 + self.light_cost(p),
            "silverfish" if tagged_infested(below) => 10.0,
            "cod" | "salmon" | "pufferfish" | "tropical_fish" | "tadpole" | "squid" | "glow_squid" => 0.0,
            "turtle" => {
                if water(p) && self.m().home().is_none() {
                    10.0
                } else if below_name == "sand" {
                    10.0
                } else {
                    self.light_cost(p)
                }
            }
            "strider" => {
                if atomic_data::state_bits::fluid_kind(self.state(p)) == 2 {
                    10.0
                } else if self.ai().in_lava {
                    f32::NEG_INFINITY
                } else {
                    0.0
                }
            }
            "bee" | "parrot" | "allay" => {
                if atomic_world::blocks::is_air(self.state(p)) { 10.0 } else { 0.0 }
            }
            "hoglin" if super::brain::brain(self.m()).and_then(|b| b.at(super::brain::Mem::Repellent)).is_some_and(|r| crate::vanilla::sculk::dist2(r.1, p) < 64) => -1.0,
            "hoglin" => {
                if below_name == "crimson_nylium" { 10.0 } else { 0.0 }
            }
            "mooshroom" if below_name == "mycelium" => 10.0,
            "piglin" | "piglin_brute" | "warden" | "creaking" | "villager" | "wandering_trader" | "iron_golem" | "snow_golem"
            | "dolphin" | "axolotl" => 0.0,
            "zombified_piglin" => -self.light_cost(p),
            _ => match self.m().def().category {
                MobCategory::Monster => -self.light_cost(p),
                _ if below_name == "grass_block" => 10.0,
                _ => self.light_cost(p),
            },
        }
    }
}

fn tagged_infested(st: u16) -> bool {
    matches!(
        atomic_data::block_def_for_state(st).name,
        "stone" | "deepslate" | "cobblestone" | "stone_bricks" | "mossy_stone_bricks" | "cracked_stone_bricks" | "chiseled_stone_bricks"
    )
}
