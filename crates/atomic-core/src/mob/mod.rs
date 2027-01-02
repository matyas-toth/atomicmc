//! Mobs: vanilla's living entity physics, controls, navigation and goal selectors.
//!
//! [`WorldMob`] keeps what every mob needs. Everything the AI works with lives in a boxed
//! [`MobAi`] that is created when the mob first gets close to a player, so mobs in quiet parts of
//! a world stay small.

pub mod angry;
pub mod beasts;
pub mod breeze;
pub mod bees;
pub mod birth;
pub mod brain;
pub mod control;
pub mod creaking;
pub mod dragon;
pub mod fight;
pub mod foxes;
pub mod gear;
pub mod ghasts;
pub mod goals;
pub mod golem;
pub mod habits;
pub mod kinds;
pub mod heirs;
pub mod hurt;
pub mod illagers;
pub mod life;
pub mod living;
pub mod meta;
pub mod minds;
pub mod nav;
pub(crate) mod near;
pub mod pandas;
pub mod path;
pub mod piglins;
pub mod raids;
pub mod ravager;
pub mod shulkers;
pub mod sounds;
pub mod spawner;
pub mod special;
pub mod steered;
pub mod turning;
pub mod villagers;
pub mod warden;
pub mod wander;
pub mod wanderers;

use atomic_data::BlockClass;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{clip_blocks, Aabb};
use atomic_world::section::SectionInterner;
use atomic_world::Dimension;

use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::attributes::{self, attr, AttrHolder};

/// Per-entity random source (`RandomSource.create()` is seeded from the clock in vanilla).
#[derive(Debug, Clone, Copy)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `nextInt(n)`
    pub fn int(&mut self, n: i32) -> i32 {
        (((self.next() >> 32) * n.max(1) as u64) >> 32) as i32
    }

    /// `nextFloat()`
    pub fn f32(&mut self) -> f32 {
        (self.next() >> 40) as f32 * (1.0 / (1u32 << 24) as f32)
    }

    /// `nextDouble()`
    pub fn f64(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    pub fn bool(&mut self) -> bool {
        self.next() >> 63 != 0
    }

    pub fn gaussian(&mut self) -> f64 {
        loop {
            let (a, b) = (self.f64() * 2.0 - 1.0, self.f64() * 2.0 - 1.0);
            let s = a * a + b * b;
            if s < 1.0 && s != 0.0 {
                return a * (-2.0 * s.ln() / s).sqrt();
            }
        }
    }
}

pub fn wrap_degrees(v: f32) -> f32 {
    let f = v % 360.0;
    if f >= 180.0 {
        f - 360.0
    } else if f < -180.0 {
        f + 360.0
    } else {
        f
    }
}

/// `Mth.rotateIfNecessary`
pub fn rotate_if_necessary(from: f32, to: f32, max: f32) -> f32 {
    to - wrap_degrees(to - from).clamp(-max, max)
}

/// `Control.rotateTowards`
pub fn rotate_towards(from: f32, to: f32, max: f32) -> f32 {
    from + wrap_degrees(to - from).clamp(-max, max)
}

/// `Mth.sin`: a table of 65536 entries.
pub fn sin(v: f32) -> f32 {
    table()[(v * 10430.378) as i32 as usize & 65535]
}

pub fn cos(v: f32) -> f32 {
    table()[(v * 10430.378 + 16384.0) as i32 as usize & 65535]
}

/// `Mth.atan2`: a table of arc sines and one step of refinement.
pub fn atan2(y: f64, x: f64) -> f64 {
    static T: std::sync::OnceLock<Vec<(f64, f64)>> = std::sync::OnceLock::new();
    const BIAS: f64 = f64::from_bits(4805340802404319232);
    let d = x * x + y * y;
    let (minus, back) = (y < 0.0, x < 0.0);
    let (mut y, mut x) = (y.abs(), x.abs());
    let steep = y > x;
    if steep {
        std::mem::swap(&mut x, &mut y);
    }
    // fastInvSqrt
    let g = f64::from_bits((6910469410427058090i64 - (d.to_bits() as i64 >> 1)) as u64);
    let inv = g * (1.5 - 0.5 * d * g * g);
    (x, y) = (x * inv, y * inv);
    let d2 = BIAS + y;
    let t = T.get_or_init(|| (0..257).map(|i| (i as f64 / 256.0).asin()).map(|a| (a, a.cos())).collect());
    let (asin, cos) = t[(d2.to_bits() as i32).clamp(0, 256) as usize];
    let d6 = y * cos - x * (d2 - BIAS);
    let mut a = asin + (6.0 + d6 * d6) * d6 * 0.16666666666666666;
    if steep {
        a = std::f64::consts::FRAC_PI_2 - a;
    }
    if back {
        a = std::f64::consts::PI - a;
    }
    if minus { -a } else { a }
}

fn table() -> &'static [f32; 65536] {
    static T: std::sync::OnceLock<Box<[f32; 65536]>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let v: Vec<f32> = (0..65536).map(|i| (i as f64 * std::f64::consts::PI * 2.0 / 65536.0).sin() as f32).collect();
        v.into_boxed_slice().try_into().unwrap()
    })
}

pub const RAD: f32 = std::f32::consts::PI / 180.0;

/// Yaw looking along `(dx, dz)`.
pub fn yaw_to(dx: f64, dz: f64) -> f32 {
    (atan2(dz, dx) * 180.0 / std::f32::consts::PI as f64) as f32 - 90.0
}

/// AI and physics state of an active mob.
#[derive(Debug, Clone)]
pub struct MobAi {
    pub rng: Rng,
    pub tick_count: u32,
    pub pitch: f32,
    pub head_yaw: f32,
    pub body_yaw: f32,
    pub on_ground: bool,
    pub h_collision: bool,
    pub in_water: bool,
    pub in_lava: bool,
    pub eye_in_water: bool,
    pub water_h: f64,
    pub lava_h: f64,
    pub fall_distance: f64,
    /// `gallopSoundCounter`
    pub gallop: u16,
    /// `flyDist`, `nextFlap`
    pub fly_dist: f32,
    pub next_flap: f32,
    /// `stuckSpeedMultiplier` (cobweb, berry bushes, powder snow).
    pub stuck: [f64; 3],
    pub in_powder_snow: bool,
    pub was_in_powder_snow: bool,
    pub frozen_ticks: i32,
    /// `Zombie.inWaterTime`, `Skeleton.inPowderSnowTime`
    pub soaked: i32,
    pub air: i16,
    pub xxa: f32,
    pub yya: f32,
    pub zza: f32,
    pub speed: f32,
    pub jumping: bool,
    pub no_jump_delay: u8,
    pub no_physics: bool,
    /// `shouldDiscardFriction`
    pub frictionless: bool,
    /// `hasImpulse`: tell clients right away.
    pub impulse: bool,
    /// Last position (`xo`, `zo`).
    pub old: [f64; 3],
    /// Attack animation time left (`swinging`).
    pub swing: u8,
    pub mv: control::Move,
    pub look: control::Look,
    pub body: control::Body,
    pub jump: bool,
    pub nav: nav::Nav,
    pub goals: Vec<goals::Slot>,
    pub targets: Vec<goals::Slot>,
    /// Goal flags switched off (`setControlFlag`).
    pub disabled: u8,
    pub target: Option<i32>,
    pub aggressive: bool,
    /// Ticks an item has been used for (bows, crossbows); 0 = not using.
    pub using: u16,
    /// `Sensing`: line of sight results of this tick.
    pub seen: Vec<(i32, bool)>,
    pub malus: path::Malus,
    pub special: special::Special,
    pub sent: Sent,
    /// Equipment and attributes clients have been told about.
    /// Where a lead pulls it and how fast.
    pub follow: Option<([f64; 3], f64)>,
    /// Boss bar as last shown.
    pub bar: f32,
    /// `getPose`, when nothing else tells
    pub pose: u8,
    /// `Raider.isCelebrating`
    pub celebrating: bool,
    /// `isInSittingPose`
    pub sits: bool,
    /// Size last tick; growing ones make room for themselves.
    pub size: [f64; 2],
    /// It ticked, and nobody has been told what changed.
    pub unsent: bool,
    pub sent_gear: Option<Box<[ItemStack; 8]>>,
    /// Arrows and stings stuck in it
    pub darts: crate::vanilla::living::Stuck,
    /// Of zombified piglins
    pub grudge: angry::Grudge,
    /// Boots whose enchantments work, and the soul speed that does.
    pub boots: ItemStack,
    pub soul: u8,
    pub sent_attributes: Vec<crate::vanilla::attributes::AttrOverride>,
    /// `ambientSoundTime`
    pub ambient_time: i16,
    /// `moveDist` and `nextStep`
    pub move_dist: f32,
    pub next_step: f32,
}

/// What clients know about the mob's movement (`ServerEntity`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Sent {
    pub pos: [f64; 3],
    pub rot: (i8, i8),
    pub head: i8,
    pub vel: [f64; 3],
    pub on_ground: bool,
    pub since_teleport: u16,
    /// `wasRiding`
    pub rode: bool,
    /// Send at the next opportunity (`hasImpulse`).
    pub impulse: bool,
    pub data: meta::Meta,
    /// What the attributes were made of and which have been sent.
    pub attributes: (u64, u64),
}

/// A living entity seen by the AI.
#[derive(Debug, Clone, Copy)]
pub struct Ent {
    pub id: i32,
    pub kind: u16,
    pub player: bool,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vel: [f64; 3],
    pub w: f64,
    pub h: f64,
    pub eye: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub alive: bool,
    pub gamemode: u8,
    pub baby: bool,
    pub on_ground: bool,
    pub sneaking: bool,
    pub invisible: bool,
    pub invulnerable: bool,
    pub in_water: bool,
}

impl Ent {
    pub fn stand(&self) -> bool {
        !self.player && atomic_data::entity_def(self.kind).is_some_and(|d| d.name == "armor_stand")
    }
    pub fn pos(&self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
    pub fn eye_y(&self) -> f64 {
        self.y + self.eye
    }
    pub fn block(&self) -> BlockPos {
        BlockPos::new(self.x.floor() as i32, self.y.floor() as i32, self.z.floor() as i32)
    }
    pub fn bb(&self) -> Aabb {
        Aabb::of_entity(self.x, self.y, self.z, self.w, self.h)
    }
    pub fn dist2(&self, p: [f64; 3]) -> f64 {
        (self.x - p[0]).powi(2) + (self.y - p[1]).powi(2) + (self.z - p[2]).powi(2)
    }
    pub fn spectator(&self) -> bool {
        self.player && self.gamemode == 3
    }
    /// `EntitySelector.NO_CREATIVE_OR_SPECTATOR`
    pub fn vulnerable_player(&self) -> bool {
        !self.player || self.gamemode != 1 && self.gamemode != 3
    }
}

/// Width, height and eye height including age and size.
pub fn dims(m: &WorldMob) -> (f64, f64, f64) {
    if crate::vanilla::armor_stand::stand(m).is_some_and(|s| s.marker()) {
        return (0.0, 0.0, 0.0);
    }
    if m.sleeping().is_some() {
        return (0.2, 0.2, 0.2);
    }
    if warden::underground(m) {
        return (0.9f32 as f64, 1.0, 0.85);
    }
    let d = &crate::vanilla::entity_data::VANILLA_ENTITY_TYPES[m.entity_type_id as usize];
    let mut s = attribute(m, attr::SCALE);
    if let MobExtra::Slime { size } = m.extra {
        s *= size as f64;
    }
    if m.is_baby {
        s *= match d.name {
            "turtle" => 0.3,
            "happy_ghast" => 0.2375,
            "armadillo" => 0.6,
            "camel" => 0.45f32 as f64,
            "dolphin" => 0.65f32 as f64,
            _ => 0.5,
        };
    }
    if d.name == "shulker" {
        return (s, shulkers::height(m) * s, d.eye_height as f64 * s);
    }
    if d.name == "pufferfish" {
        let k = ([0.5, 0.7, 1.0][habits::puffed(m) as usize] * attribute(m, crate::vanilla::attributes::attr::SCALE) as f32) as f64;
        return (d.width as f64 * k, d.height as f64 * k, d.eye_height as f64 * k);
    }
    if let Some([w, h, eye]) = beasts::dims(m, d.name) {
        return (w * s, h * s, eye * s);
    }
    (d.width as f64 * s, d.height as f64 * s, d.eye_height as f64 * s)
}

/// Current attribute value of a mob.
pub fn attribute(m: &WorldMob, a: u8) -> f64 {
    if m.equipment.as_ref().is_some_and(|e| crate::vanilla::equipment::changes(&e[..], a)) || m.ai.as_ref().is_some_and(|x| x.soul > 0) {
        let all = crate::vanilla::equipment::mob_attributes(m);
        return attributes::compute_value(AttrHolder::Mob(m.entity_type_id), a, attributes::get(&all, a));
    }
    let ov = m.ext.as_ref().and_then(|e| attributes::get(&e.attributes, a));
    let base = attributes::compute_value(AttrHolder::Mob(m.entity_type_id), a, ov);
    let Some(e) = m.ext.as_ref().filter(|e| !e.effects.list.is_empty()) else { return base };
    let mods: Vec<(u8, u8)> = e.effects.list.iter().map(|e| (e.effect_id, e.amplifier)).collect();
    let all = attributes::with_effect_modifiers(&e.attributes, &mods);
    attributes::compute_value(AttrHolder::Mob(m.entity_type_id), a, attributes::get(&all, a))
}

/// One mob being ticked, with everything around it.
pub struct Cx<'a> {
    pub rt: &'a TenantRuntime,
    pub g: &'a mut TenantInner,
    pub interner: &'a SectionInterner,
    pub id: i32,
    pub i: usize,
    pub dim: Dimension,
    pub now: u64,
}

pub fn index_of(g: &TenantInner, id: i32) -> Option<usize> {
    g.mobs.binary_search_by_key(&id, |m| m.entity_id).ok()
}

impl Cx<'_> {
    pub fn m(&self) -> &WorldMob {
        &self.g.mobs[self.i]
    }
    pub fn mm(&mut self) -> &mut WorldMob {
        &mut self.g.mobs[self.i]
    }
    pub fn ai(&self) -> &MobAi {
        self.g.mobs[self.i].ai.as_ref().expect("active mob")
    }
    pub fn aim(&mut self) -> &mut MobAi {
        self.g.mobs[self.i].ai.as_mut().expect("active mob")
    }
    pub fn rng(&mut self) -> &mut Rng {
        &mut self.aim().rng
    }
    /// After something that may have removed mobs; false when this one is gone.
    pub fn sync(&mut self) -> bool {
        if self.g.mobs.get(self.i).is_some_and(|m| m.entity_id == self.id) {
            return self.m().health > 0.0;
        }
        match index_of(self.g, self.id) {
            Some(i) => {
                self.i = i;
                self.m().health > 0.0
            }
            None => false,
        }
    }
    pub fn w(&self) -> &TenantWorld {
        self.g.world_for(self.dim).expect("world of an active mob")
    }
    pub fn name(&self) -> &'static str {
        self.m().def().name
    }
    pub fn pos(&self) -> [f64; 3] {
        let m = self.m();
        [m.x, m.y, m.z]
    }
    pub fn block(&self) -> BlockPos {
        let m = self.m();
        BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32)
    }
    pub fn dims(&self) -> (f64, f64, f64) {
        dims(self.m())
    }
    pub fn bb(&self) -> Aabb {
        let (w, h, _) = self.dims();
        let m = self.m();
        Aabb::of_entity(m.x, m.y, m.z, w, h)
    }
    pub fn eye_y(&self) -> f64 {
        self.m().y + self.dims().2
    }
    pub fn vel(&self) -> [f64; 3] {
        let m = self.m();
        [m.vx, m.vy, m.vz]
    }
    pub fn set_vel(&mut self, v: [f64; 3]) {
        let m = self.mm();
        (m.vx, m.vy, m.vz) = (v[0], v[1], v[2]);
    }
    pub fn attr(&self, a: u8) -> f64 {
        attribute(self.m(), a)
    }
    pub fn state(&self, p: BlockPos) -> u16 {
        self.w().get_block(p)
    }
    pub fn has_block(&self, p: BlockPos, c: BlockClass) -> bool {
        atomic_data::is_instance(self.state(p), c)
    }
    pub fn dist2(&self, p: [f64; 3]) -> f64 {
        let m = self.m();
        (m.x - p[0]).powi(2) + (m.y - p[1]).powi(2) + (m.z - p[2]).powi(2)
    }
    pub fn dist2_to(&self, e: &Ent) -> f64 {
        self.dist2(e.pos())
    }
    pub fn difficulty(&self) -> u8 {
        self.g.difficulty(self.dim)
    }
    pub fn mob_griefing(&self) -> bool {
        self.g.rules(self.dim).get_bool(crate::vanilla::gamerules::rule::MOB_GRIEFING)
    }
    /// `Level.isBrightOutside`
    pub fn bright_outside(&self) -> bool {
        self.dim.is_overworld() && crate::tenant::sky_darken_and_angle(self.g, self.dim).0 < 4
    }

    pub fn ent(&self, id: i32) -> Option<Ent> {
        ent(self.g, id).filter(|e| self.same_dim(e))
    }
    fn same_dim(&self, e: &Ent) -> bool {
        if e.player {
            self.g.players.get(&e.id).is_some_and(|p| p.dimension == self.dim)
        } else {
            index_of(self.g, e.id).is_some_and(|i| self.g.mobs[i].dimension == self.dim)
        }
    }
    /// `getTarget()`
    pub fn target(&self) -> Option<Ent> {
        self.ai().target.and_then(|t| self.ent(t))
    }
    pub fn set_target(&mut self, t: Option<i32>) {
        self.aim().target = t;
    }

    /// `Sensing.hasLineOfSight`
    pub fn sees(&mut self, e: &Ent) -> bool {
        if self.name() == "ravager" && ravager::dazed(self) {
            return false;
        }
        if let Some(s) = self.ai().seen.iter().find(|s| s.0 == e.id) {
            return s.1;
        }
        let m = self.m();
        let from = [m.x, self.eye_y(), m.z];
        let to = [e.x, e.eye_y(), e.z];
        let d2 = (from[0] - to[0]).powi(2) + (from[1] - to[1]).powi(2) + (from[2] - to[2]).powi(2);
        let r = d2 <= 16384.0 && clip_blocks(self.w(), from, to).is_none();
        self.aim().seen.push((e.id, r));
        r
    }

    pub fn players(&self) -> impl Iterator<Item = Ent> + '_ {
        self.g.players.values().filter(|p| p.dimension == self.dim).map(|p| player_ent(p))
    }

    /// Other living mobs whose box touches `b`.
    pub fn mobs_in<'b>(&'b self, b: &'b Aabb) -> impl Iterator<Item = Ent> + 'b {
        self.mobs_of(b, |_| true)
    }

    /// Those of them that are `wanted`, which is asked first.
    pub fn mobs_of<'b>(&'b self, b: &'b Aabb, wanted: impl Fn(&WorldMob) -> bool + 'b) -> impl Iterator<Item = Ent> + 'b {
        let places = near::touching(self.g, self.dim, b);
        #[cfg(debug_assertions)]
        for (i, m) in self.g.mobs.iter().enumerate() {
            let touches = m.dimension == self.dim && m.entity_id != self.id && m.health > 0.0 && mob_ent(m).bb().intersects(b);
            assert!(!touches || places.contains(&i), "{} at {:?} was not found", m.def().name, [m.x, m.y, m.z]);
        }
        places
            .into_iter()
            .map(|i| &self.g.mobs[i])
            .filter(move |m| m.dimension == self.dim && m.entity_id != self.id && m.health > 0.0 && wanted(m))
            // Nobody is wider than the dragon.
            .filter(move |m| {
                let near = |v: f64, k: usize| v > b.min[k] - 9.0 && v < b.max[k] + 9.0;
                near(m.x, 0) && near(m.z, 2)
            })
            .map(mob_ent)
            .filter(move |e| e.bb().intersects(b))
    }

    pub fn sound(&mut self, name: &str, vol: f32, pitch: f32) {
        if self.m().ext.as_ref().is_some_and(|e| e.silent) {
            return;
        }
        let source = if self.m().is_hostile() { 5 } else { 6 };
        let p = self.pos();
        self.g.play_sound(self.dim, (p[0], p[1], p[2]), name, source, vol, pitch, None, self.rt.compression());
    }

    /// `level.broadcastEntityEvent(this, id)`
    pub fn event(&mut self, id: u8) {
        let p = atomic_protocol::packets::encode_entity_event(self.id, id, self.rt.compression());
        self.g.to_watchers(self.id, p);
    }

    /// Whether plugins let it change a block.
    pub fn may_alter(&mut self, p: BlockPos) -> bool {
        self.rt.may_alter(self.g, self.id, self.dim, p)
    }

    pub fn set_block(&mut self, p: BlockPos, st: u16, flags: u32) -> bool {
        self.rt.set_state(self.g, self.dim, self.interner, p, st, flags)
    }
}

pub fn player_ent(p: &crate::tenant::ConnectedPlayer) -> Ent {
    let (h, eye) = match p.pose {
        1 | 3 => (0.6, 0.4),
        2 => (0.2, 0.2),
        5 => (1.5, 1.27),
        _ => (1.8, 1.62),
    };
    Ent {
        id: p.entity_id,
        kind: atomic_protocol::PLAYER_ENTITY_TYPE_ID as u16,
        player: true,
        x: p.x,
        y: p.y,
        z: p.z,
        vel: [0.0; 3],
        w: 0.6,
        h,
        eye,
        yaw: p.yaw,
        pitch: p.pitch,
        alive: !p.vitals.is_dead,
        gamemode: p.gamemode,
        baby: false,
        on_ground: p.on_ground,
        sneaking: p.vitals.is_sneaking,
        invisible: p.vitals.effects.has(crate::combat::effect_id::INVISIBILITY),
        invulnerable: p.gamemode == 1,
        in_water: false,
    }
}

pub fn mob_ent(m: &WorldMob) -> Ent {
    let (w, h, eye) = dims(m);
    let ext = m.ext.as_ref();
    Ent {
        id: m.entity_id,
        kind: m.entity_type_id,
        player: false,
        x: m.x,
        y: m.y,
        z: m.z,
        vel: [m.vx, m.vy, m.vz],
        w,
        h,
        eye,
        yaw: m.yaw,
        pitch: m.pitch(),
        alive: m.health > 0.0,
        gamemode: 0,
        baby: m.is_baby,
        on_ground: m.ai.as_ref().is_none_or(|a| a.on_ground),
        sneaking: false,
        invisible: ext.is_some_and(|e| e.effects.has(crate::combat::effect_id::INVISIBILITY)),
        invulnerable: ext.is_some_and(|e| e.invulnerable),
        in_water: m.ai.as_ref().is_some_and(|a| a.in_water),
    }
}

pub fn ent(g: &TenantInner, id: i32) -> Option<Ent> {
    if let Some(p) = g.players.get(&id) {
        return Some(player_ent(p));
    }
    index_of(g, id).map(|i| mob_ent(&g.mobs[i]))
}

impl MobAi {
    /// Take over what NBT said about things that change while ticking.
    pub fn adopt(&mut self, n: &mut crate::vanilla::nbt::Compound) {
        let mut take = |k: &str| n.remove(k).and_then(|v| v.as_f64());
        if let Some(v) = take("Air") {
            self.air = v as i16;
        }
        if let Some(v) = take("TicksFrozen") {
            self.frozen_ticks = v as i32;
        }
        if let Some(v) = take("OnGround") {
            self.on_ground = v != 0.0;
        }
        if let (Some(v), special::Special::Slime { on_ground }) = (take("wasOnGround"), &mut self.special) {
            *on_ground = v != 0.0;
        }
        if let Some(v) = take("fall_distance") {
            self.fall_distance = v;
        }
        if let special::Special::Beast(b) = &mut self.special {
            b.scute = take("scute_time").map_or(b.scute, |v| v as i32);
            use crate::vanilla::nbt::Tag;
            if let Some(Tag::String(s)) = n.remove("state") {
                b.state = beasts::STATES.iter().position(|x| *x == s).unwrap_or(0) as u8;
            }
            if let Some(Tag::List(l)) = n.remove("Inventory") {
                b.bag = l.first().and_then(Tag::as_compound).and_then(crate::vanilla::cmd_data::item_from_nbt).unwrap_or(ItemStack::EMPTY);
            }
            return;
        }
        if let special::Special::Happy(h) = &mut self.special {
            h.still = take("still_timeout").map_or(h.still, |v| v as i32);
        }
        if let special::Special::Fox(f) = &mut self.special {
            for (k, flag) in [("Sleeping", foxes::SLEEPS), ("Crouching", foxes::CROUCHES)] {
                if take(k).is_some_and(|v| v != 0.0) {
                    f.flags |= flag;
                }
            }
        }
        if let special::Special::Turtle { eggs, home, .. } = &mut self.special {
            *eggs |= take("has_egg").is_some_and(|v| v != 0.0);
            if let Some(crate::vanilla::nbt::Tag::IntArray(p)) = n.get("home_pos").filter(|t| matches!(t, crate::vanilla::nbt::Tag::IntArray(a) if a.len() == 3)) {
                *home = atomic_protocol::types::BlockPos::new(p[0], p[1], p[2]);
            }
            n.remove("home_pos");
            return;
        }
        if let special::Special::Bee(b) = &mut self.special {
            use crate::vanilla::nbt::Tag;
            let on = |v: Option<f64>| v.is_some_and(|v| v != 0.0);
            b.nectar |= on(take("HasNectar"));
            if on(take("HasStung")) {
                b.stung = b.stung.max(1);
            }
            b.empty_for = take("TicksSincePollination").map_or(b.empty_for, |v| v as i32);
            b.stay_out = take("CannotEnterHiveTicks").map_or(b.stay_out, |v| v as i32);
            b.crops = take("CropsGrownSincePollination").map_or(b.crops, |v| v as i32);
            let mut place = |k: &str| match n.remove(k) {
                Some(Tag::IntArray(a)) if a.len() == 3 => Some(atomic_protocol::types::BlockPos::new(a[0], a[1], a[2])),
                _ => None,
            };
            b.hive = place("hive_pos").or(b.hive);
            b.flower = place("flower_pos").or(b.flower);
        }
    }
}

/// Paper's `ActivationType`
#[derive(Clone, Copy, PartialEq, Eq)]
enum Activation {
    Water,
    Flying,
    Villager,
    Monster,
    Animal,
    Raider,
    Misc,
}

impl Activation {
    fn of(m: &WorldMob) -> Self {
        let name = m.def().name;
        if living::water_animal(name) || name == "dolphin" {
            Self::Water
        } else if name == "villager" {
            Self::Villager
        } else if matches!(name, "ghast" | "phantom") {
            Self::Flying
        } else if raids::is_raider(name) {
            Self::Raider
        } else if m.is_hostile() {
            Self::Monster
        } else if crate::vanilla::armor_stand::is_stand(m) {
            Self::Misc
        } else {
            Self::Animal
        }
    }

    /// Spigot's activation range: how far from a player mobs keep ticking.
    fn range(self) -> f64 {
        match self {
            Self::Raider => 64.0,
            Self::Water | Self::Misc => 16.0,
            _ => 32.0,
        }
    }

    /// `wake-up-inactive`: which budget, how many at once, after how many ticks asleep.
    fn naps(self) -> Option<(usize, u8, u64)> {
        match self {
            Self::Animal => Some((0, 4, 1200)),
            Self::Villager => Some((1, 4, 600)),
            Self::Flying => Some((2, 8, 200)),
            Self::Monster | Self::Raider => Some((3, 8, 400)),
            Self::Water | Self::Misc => None,
        }
    }
}

/// How many sleeping mobs may still be woken, per dimension and budget of [`Activation::naps`]. One more each tick.
pub type Naps = rustc_hash::FxHashMap<Dimension, [u8; 4]>;
/// How long mobs that were woken stay up.
const WOKEN_FOR: u64 = 100;
/// A mob does not sleep in its first ticks.
const FRESH_FOR: u64 = 200;

/// `LivingEntity.igniteForTicks`
pub fn set_alight(m: &mut WorldMob, ticks: i32) {
    let k = crate::vanilla::attributes::attr_id("burning_time").map_or(1.0, |a| attribute(m, a));
    m.fire_ticks = m.fire_ticks.max((ticks as f64 * k).ceil() as u16);
}

/// Mobs with a `DynamicGameEventListener`.
pub fn listens(m: &WorldMob) -> bool {
    m.def().name == "warden"
}

/// Armor stands have no mind that could be switched off, and the fight of a dragon has to end.
fn has_no_mind(m: &WorldMob) -> bool {
    crate::vanilla::armor_stand::is_stand(m) || dragon::is_dragon(m)
}

/// Give a mob what it needs to act, if it has not done so yet.
fn wake_mind(m: &mut WorldMob, now: u64) {
    if m.ai.is_none() {
        let mut ai = kinds::create_ai(m, now);
        // Clients have been shown the mob as it stands.
        let at = meta::Now { pos: [m.x, m.y, m.z], vel: [0.0; 3], yaw: m.yaw, pitch: 0.0, head: m.yaw, on_ground: false };
        ai.sent.rest_at(&at);
        ai.sent.data = meta::meta(m);
        ai.sent.attributes = meta::attribute_state(m);
        ai.sent_gear = m.equipment.clone();
        ai.sent_attributes = meta::synced_attributes(m);
        if let Some(k) = m.keep.as_mut() {
            if let Some(n) = k.nbt.as_mut() {
                ai.adopt(n);
            }
            k.nbt.take_if(|n| n.is_empty());
            if let special::Special::Creeper { ignited, .. } = &mut ai.special {
                *ignited |= k.ignited;
            }
        }
        m.ai = Some(Box::new(ai));
    }
}

impl TenantRuntime {
    /// `ServerLevel.tick`: every mob near a player.
    pub(crate) fn tick_mobs(&self, g: &mut TenantInner, now: u64, interner: &SectionInterner) {
        self.tick_dying(g, now);
        if now % 20 == 0 {
            for dim in g.dimensions() {
                if g.world_for(dim).is_some_and(|w| w.mobs_listen) {
                    let any = g.mobs.iter().any(|m| m.dimension == dim && listens(m));
                    g.world_for_mut(dim).mobs_listen = any;
                }
            }
        }
        if g.mobs.is_empty() {
            return;
        }
        let still = !g.features().mob_ai;
        if still {
            self.bury_doomed(g);
            self.stand_still(g, now);
            if !g.mobs.iter().any(has_no_mind) {
                return;
            }
        }
        if !g.mobs.is_sorted_by_key(|m| m.entity_id) {
            g.mobs.sort_by_key(|m| m.entity_id);
        }
        let players: Vec<(Dimension, f64, f64, f64)> =
            g.players.values().filter(|p| p.gamemode != 3 && !p.vitals.is_dead).map(|p| (p.dimension, p.x, p.y, p.z)).collect();
        g.near = Some(near::Near::new(g));
        g.riding.crowd = crate::vanilla::minecart::Crowd::new(g, false);
        for l in g.naps.values_mut() {
            for (n, max) in l.iter_mut().zip([4, 4, 8, 8]) {
                *n = (*n + 1).min(max);
            }
        }
        let last = g.mobs.last().map_or(0, |m| m.entity_id);
        let mut before: Option<(usize, i32)> = None;
        loop {
            let i = match before {
                None => 0,
                // Hardly ever has somebody come or gone meanwhile.
                Some((i, id)) if g.mobs.get(i).is_some_and(|m| m.entity_id == id) => i + 1,
                Some((_, id)) => g.mobs.partition_point(|m| m.entity_id <= id),
            };
            let Some(m) = g.mobs.get(i).filter(|m| m.entity_id <= last) else { break };
            let id = m.entity_id;
            before = Some((i, id));
            // Passengers tick with their vehicle.
            let flies = dragon::is_dragon(m);
            if m.health <= 0.0 && !flies || m.vehicle.is_some() || still && !has_no_mind(m) {
                continue;
            }
            // Entities further away than the simulation distance do not tick at all.
            // Whoever fights the dragon keeps its island going. Spectators count like everybody else.
            let ticks = near::player_within(g, m, if flies { 192.0 } else { 10.0 * 16.0 }) || g.world_for(m.dimension).is_some_and(|w| w.runs_at(m.x, m.z));
            if !ticks || g.world_for(m.dimension).is_some_and(|w| !w.awake_or_ask(m.x, m.z)) || self.check_despawn(g, i, &players, now) {
                continue;
            }
            self.tick_mob(g, i, now, interner);
            self.bury_doomed(g);
            self.tick_passengers(g, id, now, interner);
            near::moved(g, id);
        }
        g.near = None;
    }

    /// What clients see of this tick, once everything has pushed everything.
    pub(crate) fn send_mob_changes(&self, g: &mut TenantInner, now: u64, interner: &SectionInterner) {
        for i in 0..g.mobs.len() {
            let m = &mut g.mobs[i];
            if !m.ai.as_mut().is_some_and(|a| std::mem::take(&mut a.unsent)) {
                continue;
            }
            let (id, dim) = (m.entity_id, m.dimension);
            meta::send_changes(&mut Cx { rt: self, g, interner, id, i, dim, now });
        }
    }

    /// Without `feature_mob_ai` mobs do nothing at all. Players still name, dye and dress them, so every few ticks
    /// clients hear what is new about those nearby.
    fn stand_still(&self, g: &mut TenantInner, now: u64) {
        const EVERY: u64 = 4;
        for i in 0..g.mobs.len() {
            let m = &g.mobs[i];
            if (now + m.entity_id as u64) % EVERY != 0 || has_no_mind(m) || !near::player_within(g, m, 10.0 * 16.0) {
                continue;
            }
            let m = &mut g.mobs[i];
            (m.vx, m.vy, m.vz) = (0.0, 0.0, 0.0);
            wake_mind(m, now);
            if let Some(a) = &mut m.ai {
                // The count decides what is sent again after a while.
                a.tick_count = if a.tick_count == 0 { 1 } else { a.tick_count + EVERY as u32 };
                a.unsent = true;
            }
        }
    }

    /// One tick of a mob, unless it sleeps outside of its activation range.
    pub(crate) fn tick_mob(&self, g: &mut TenantInner, i: usize, now: u64, interner: &SectionInterner) {
        let m = &g.mobs[i];
        if !g.features().mob_ai && !has_no_mind(m) {
            return;
        }
        let id = m.entity_id;
        if dragon::is_dragon(m) {
            let (dim, no_ai) = (m.dimension, m.no_ai() || !g.features().mob_ai);
            if m.ai.is_none() {
                let mut ai = kinds::create_ai(m, now);
                ai.sent.rest_at(&meta::Now { pos: [m.x, m.y, m.z], vel: [0.0; 3], yaw: m.yaw, pitch: 0.0, head: m.yaw, on_ground: false });
                ai.sent.data = meta::meta(m);
                ai.sent.attributes = meta::attribute_state(m);
                g.mobs[i].ai = Some(Box::new(ai));
            }
            dragon::tick(&mut Cx { rt: self, g, interner, id, i, dim, now }, no_ai);
            return;
        }
        let kind = Activation::of(m);
        let r = kind.range() + 0.3;
        let close = near::player_within(g, m, r);
        let dim = m.dimension;
        let no_ai = m.no_ai();
        let up = m.def().name == "wither" || g.portals.crossings.contains_key(&id);
        let m = &mut g.mobs[i];
        if m.ai.is_none() {
            m.active_until = now + FRESH_FOR;
        } else if close || up && m.active_until <= now {
            m.active_until = now + 1;
        } else if m.active_until <= now {
            // Asleep; look every second whether something keeps it going.
            let slept = now - m.active_until;
            if slept % 20 != 0 {
                m.no_action = m.no_action.saturating_add(1);
                if m.age != 0 {
                    m.age -= m.age.signum();
                    let grew = m.is_baby && m.age == 0;
                    m.is_baby = m.age < 0;
                    if grew {
                        beasts::came_of_age(m);
                    }
                }
                // tick-inactive-villagers
                if kind == Activation::Villager {
                    self.tick_villager(g, id);
                    if !no_ai && g.mobs.get(i).is_some_and(|m| m.entity_id == id) {
                        let mut c = Cx { rt: self, g: &mut *g, interner, id, i, dim, now };
                        c.g.world_for_mut(dim);
                        special::think(&mut c);
                    }
                }
                return;
            }
            let woken = kind.naps().is_some_and(|(k, max, every)| {
                let left = &mut g.naps.entry(dim).or_insert([4, 4, 8, 8])[k];
                let up = slept > every && *left > 0;
                *left = (*left - up as u8).min(max);
                up
            });
            m.active_until = now + if woken { WOKEN_FOR } else { living::immunity(m, slept) };
        }
        wake_mind(m, now);
        if g.mobs[i].keep.is_some() {
            self.tick_kept(g, id);
            if g.mobs.get(i).is_some_and(|m| m.entity_id == id && crate::vanilla::villager::villager(m).is_some()) {
                self.tick_villager(g, id);
            }
            // Cured or gone home
            if g.mobs.get(i).is_none_or(|m| m.entity_id != id) {
                return;
            }
        }
        let mut c = Cx { rt: self, g: &mut *g, interner, id, i, dim, now };
        c.g.world_for_mut(dim);
        if listens(c.m()) {
            c.g.world_for_mut(dim).mobs_listen = true;
            warden::tick_ears(&mut c);
        }
        living::tick(&mut c, no_ai);
    }
}
