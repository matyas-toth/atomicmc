//! Fishing rods and their bobbers (`FishingRodItem`, `FishingHook`).

use atomic_world::sculk::Event;
use super::entity_tick::entity_move;
use super::use_item::name_of;
use crate::mob_ai::{DroppedItemEntity, ExperienceOrbEntity, GenericEntity};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::{is_instance, state_bits, BlockClass};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::encode_entity_event;
use atomic_protocol::types::BlockPos;
use atomic_world::loot::{self, Params, Who};
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{clip_blocks, fluid_push, Aabb};
use atomic_world::{blocks, Dimension};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Flying,
    Hooked,
    Bobbing,
}

/// A bobber in the world; the entity itself is among the generic ones.
#[derive(Debug, Clone)]
pub struct Hook {
    pub id: i32,
    pub owner: i32,
    state: State,
    pub hooked: Option<i32>,
    pub biting: bool,
    nibble: i32,
    until_lured: i32,
    until_hooked: i32,
    angle: f32,
    open_water: bool,
    out_of_water: i32,
    life: i32,
    luck: i32,
    lure: i32,
    pub on_ground: bool,
}

/// `BlockPos.containing`
fn block_at(p: [f64; 3]) -> BlockPos {
    BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
}

fn triangle(w: &mut TenantWorld, mid: f64, dev: f64) -> f64 {
    mid + dev * (w.rand_f64() - w.rand_f64())
}

fn between(w: &mut TenantWorld, a: f32, b: f32) -> f32 {
    a + w.rand_f32() * (b - a)
}

/// `Projectile.lerpRotation`
fn turn(mut from: f32, to: f32) -> f32 {
    while to - from < -180.0 {
        from -= 360.0;
    }
    while to - from >= 180.0 {
        from += 360.0;
    }
    from + 0.2 * (to - from)
}

/// `FishingHook.calculateOpenWater`: nothing but water below and air above within two blocks.
fn open_water(w: &TenantWorld, p: BlockPos) -> bool {
    #[derive(PartialEq, Clone, Copy)]
    enum Of {
        Air,
        Water,
        Other,
    }
    let of = |q: BlockPos| {
        let st = w.get_block(q);
        if blocks::is_air(st) || atomic_data::block_def_for_state(st).name == "lily_pad" {
            Of::Air
        } else if state_bits::fluid_kind(st) == 1 && state_bits::fluid_source(st) && atomic_data::collision_boxes(st).is_empty() {
            Of::Water
        } else {
            Of::Other
        }
    };
    let mut last = Of::Other;
    for y in -1..=2 {
        let first = of(BlockPos::new(p.x - 2, p.y + y, p.z - 2));
        let same = (-2..=2).all(|x| (-2..=2).all(|z| of(BlockPos::new(p.x + x, p.y + y, p.z + z)) == first));
        let layer = if same { first } else { Of::Other };
        if layer == Of::Other || layer == Of::Air && last == Of::Other || layer == Of::Water && last == Of::Air {
            return false;
        }
        last = layer;
    }
    true
}

/// Velocity of the bobber when its owner throws it (`FishingHook(player, level, ...)`).
fn thrown(w: &mut TenantWorld, yaw: f32, pitch: f32) -> ([f64; 3], [f64; 2]) {
    let rad = std::f32::consts::PI / 180.0;
    use crate::mob::{cos, sin};
    let turned = -yaw * rad - std::f32::consts::PI;
    let (f, up) = (-cos(-pitch * rad), sin(-pitch * rad));
    let (cos, sin) = (cos(turned), sin(turned));
    let v = [-sin as f64, (-(up / f)).clamp(-5.0, 5.0) as f64, -cos as f64];
    let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let v = v.map(|x| x * (0.6 / len + triangle(w, 0.5, 0.0103365)));
    (v, [sin as f64 * 0.3, cos as f64 * 0.3])
}

impl TenantInner {
    pub fn hook_of(&self, owner: i32) -> Option<&Hook> {
        self.hooks.iter().find(|h| h.owner == owner)
    }
}

impl TenantRuntime {
    /// `FishingRodItem.use`
    pub(crate) fn use_fishing_rod(&self, g: &mut TenantInner, eid: i32, hand: u8, rod: ItemStack) {
        let Some((dim, pos, yaw, pitch)) = g.players.get(&eid).map(|p| {
            (p.dimension, [p.x, p.y + super::player_move::dims(p).2, p.z], p.yaw, p.pitch)
        }) else {
            return;
        };
        let snd = 0.4 / (g.world_for_mut(dim).rand_f32() * 0.4 + 0.8);
        // `Player.fishing` is cleared when the bobber goes, whatever took it.
        if let Some(h) = g.hook_of(eid).filter(|h| !g.generic_entities.iter().any(|e| e.entity_id == h.id)).map(|h| h.id) {
            self.drop_hook(g, h);
        }
        if g.hook_of(eid).is_some() {
            let worn = self.retrieve_hook(g, eid, rod);
            if worn > 0 {
                self.hurt_hand(g, eid, hand, worn);
            }
            self.player_sound(g, eid, "entity.fishing_bobber.retrieve", 6, 1.0, snd, false);
            g.entity_event(Event::ItemInteractFinish, eid, eid);
            return;
        }
        self.player_sound(g, eid, "entity.fishing_bobber.throw", 6, 0.5, snd, false);
        let (vel, back) = thrown(g.world_for_mut(dim), yaw, pitch);
        let id = self.alloc_entity_id();
        let h = (vel[0] * vel[0] + vel[2] * vel[2]).sqrt();
        g.generic_entities.push(GenericEntity {
            entity_id: id,
            uuid: Uuid::new_v4(),
            entity_type_id: atomic_data::entity_id_by_name("fishing_bobber").unwrap_or(0),
            dimension: dim,
            x: pos[0] - back[0],
            y: pos[1],
            z: pos[2] - back[1],
            yaw: crate::mob::atan2(vel[0], vel[2]).to_degrees() as f32,
            pitch: crate::mob::atan2(vel[1], h).to_degrees() as f32,
            vel,
            age: 0,
            state: [0; 5],
            collided: false,
            nbt: None,
        });
        g.game_event(dim, Event::ProjectileShoot, [pos[0] - back[0], pos[1], pos[2] - back[1]], eid, 0);
        g.hooks.push(Hook {
            id,
            owner: eid,
            state: State::Flying,
            hooked: None,
            biting: false,
            nibble: 0,
            until_lured: 0,
            until_hooked: 0,
            angle: 0.0,
            open_water: true,
            out_of_water: 0,
            life: 0,
            luck: rod.enchant_level_by_name("luck_of_the_sea") as i32,
            lure: rod.enchant_level_by_name("lure") as i32 * 100,
            on_ground: false,
        });
    }

    /// `shouldStopFishing`: the owner is gone, too far away, or has put the rod down.
    fn stops_fishing(&self, g: &TenantInner, h: &Hook) -> bool {
        let (Some(p), Some(e)) = (g.players.get(&h.owner), g.generic_entities.iter().find(|e| e.entity_id == h.id)) else { return true };
        let rod = |s: &ItemStack| name_of(s) == "fishing_rod";
        let holds = rod(&p.inventory.hotbar_slot(p.held_slot)) || rod(&p.inventory.slots[45]);
        let d = (p.x - e.x).powi(2) + (p.y - e.y).powi(2) + (p.z - e.z).powi(2);
        p.vitals.is_dead || p.dimension != e.dimension || !holds || d > 1024.0
    }

    pub(crate) fn drop_hook(&self, g: &mut TenantInner, id: i32) {
        g.hooks.retain(|h| h.id != id);
        g.generic_entities.retain(|e| e.entity_id != id);
    }

    /// `FishingHook.retrieve`: how much the rod wears.
    fn retrieve_hook(&self, g: &mut TenantInner, eid: i32, rod: ItemStack) -> u16 {
        let Some(h) = g.hook_of(eid).cloned() else { return 0 };
        if self.stops_fishing(g, &h) {
            self.drop_hook(g, h.id);
            return 0;
        }
        let Some((dim, at)) = g.generic_entities.iter().find(|e| e.entity_id == h.id).map(|e| (e.dimension, [e.x, e.y, e.z])) else { return 0 };
        let p = &g.players[&eid];
        let to = [p.x - at[0], p.y - at[1], p.z - at[2]];
        let home = [p.x, p.y + 0.5, p.z + 0.5];
        let mut wear = 0;
        if let Some(t) = h.hooked {
            let pull = to.map(|v| v * 0.1);
            let mut item = None;
            if let Some(i) = g.dropped_items.iter_mut().find(|i| i.entity_id == t) {
                (i.vx, i.vy, i.vz) = (i.vx + pull[0], i.vy + pull[1], i.vz + pull[2]);
                item = Some(i.item);
            } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == t) {
                (m.vx, m.vy, m.vz) = (m.vx + pull[0], m.vy + pull[1], m.vz + pull[2]);
            } else if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == t) {
                (v.vx, v.vy, v.vz) = (v.vx + pull[0], v.vy + pull[1], v.vz + pull[2]);
            } else if let Some(p) = g.players.get_mut(&t) {
                // Players pull themselves when they hear of it.
                p.moves.watch.pushed(pull);
            }
            self.rod_hooked(g, eid, rod, Some(t), item.as_slice());
            g.to_watchers(h.id, encode_entity_event(h.id, 31, self.compression()));
            wear = if item.is_some() { 3 } else { 5 };
        } else if h.nibble > 0 {
            let caught = {
                let g = &*g;
                let who = Who { kind: "fishing_bobber", open_water: h.open_water, ..Who::default() };
                let luck = h.luck as f32 + self.player_luck(g, eid);
                match (loot::table("gameplay/fishing"), g.world_for(dim)) {
                    (Some(t), Some(w)) => {
                        let p = Params { world: Some(w), origin: Some(block_at(at)), this: who, tool: Some(rod), luck, ..Params::default() };
                        t.items(&p, &w.loot, 0)
                    }
                    _ => Vec::new(),
                }
            };
            self.rod_hooked(g, eid, rod, None, &caught);
            for item in caught {
                if atomic_world::vdata::tag("item", "fishes").contains(&name_of(&item)) {
                    self.award_custom(g, eid, "fish_caught", 1);
                }
                let len = to.iter().map(|v| v * v).sum::<f64>().sqrt();
                let id = self.alloc_entity_id();
                g.dropped_items.push(DroppedItemEntity {
                    no_gravity: false,
                    fall_distance: 0.0,
                    entity_id: id,
                    uuid: Uuid::new_v4(),
                    dimension: dim,
                    item,
                    x: at[0],
                    y: at[1],
                    z: at[2],
                    pickup_delay: 0,
                    age_ticks: 0,
                    health: super::lying::HEALTH,
                    fire: 0,
                    vx: to[0] * 0.1,
                    vy: to[1] * 0.1 + len.sqrt() * 0.08,
                    vz: to[2] * 0.1,
                    on_ground: false,
                    tick_count: 0,
                    in_water: false,
                    water_h: 0.0,
                    lava_h: 0.0,
            step: None,
                });
                let value = g.world_for_mut(dim).rand_int(6) as i32 + 1;
                g.xp_orbs.push(ExperienceOrbEntity {
                    no_gravity: false,
                    fall_distance: 0.0,
                    entity_id: self.alloc_entity_id(),
                    uuid: Uuid::new_v4(),
                    dimension: dim,
                    x: home[0],
                    y: home[1],
                    z: home[2],
                    vx: 0.0,
                    vy: 0.0,
                    vz: 0.0,
                    value,
                    count: 1,
                    age: 0,
                    health: 5,
                    fire: 0,
                    tick_count: 0,
                    on_ground: false,
                    following: None,
                });
            }
            g.survival_dirty = true;
            wear = 1;
        }
        if h.on_ground {
            wear = 2;
        }
        self.drop_hook(g, h.id);
        wear
    }

    /// `Attributes.LUCK`
    fn player_luck(&self, g: &TenantInner, eid: i32) -> f32 {
        let Some(p) = g.players.get(&eid) else { return 0.0 };
        super::living::player_attribute(p, "luck") as f32
    }

    /// `FishingRodHookedTrigger`
    fn rod_hooked(&self, g: &mut TenantInner, eid: i32, rod: ItemStack, entity: Option<i32>, items: &[ItemStack]) {
        use super::advancements::{about, item_matches};
        let caught = entity.and_then(|e| g.subject(e));
        self.criterion(g, eid, "fishing_rod_hooked", &|g, w, me| {
            (w["rod"].is_null() || item_matches(&w["rod"], &rod))
                && (w["entity"].is_null() || caught.as_ref().is_some_and(|c| about(g, &w["entity"], c, me.pos)))
                && (w["item"].is_null() || items.iter().any(|i| item_matches(&w["item"], i)))
        });
    }

    /// `FishingHook.tick`; false when the bobber is gone.
    pub(crate) fn tick_hook(&self, g: &mut TenantInner, i: usize) -> bool {
        let id = g.generic_entities[i].entity_id;
        let Some(k) = g.hooks.iter().position(|h| h.id == id) else { return false };
        let mut h = g.hooks[k].clone();
        if self.stops_fishing(g, &h) {
            g.hooks.remove(k);
            return false;
        }
        if h.on_ground {
            h.life += 1;
            if h.life >= 1200 {
                g.hooks.remove(k);
                return false;
            }
        } else {
            h.life = 0;
        }
        let e = &g.generic_entities[i];
        let (dim, mut p, mut v, mut rot) = (e.dimension, [e.x, e.y, e.z], e.vel, (e.yaw, e.pitch));
        let w = g.world_for_mut(dim);
        // Entity.baseTick: currents push it.
        fluid_push(w, &Aabb::of_entity(p[0], p[1], p[2], 0.25, 0.25), &mut v, true, 0.014, false, false);
        let at = block_at(p);
        let st = w.get_block(at);
        let wet = state_bits::fluid_kind(st) == 1;
        let deep = if !wet {
            0.0
        } else if state_bits::fluid_kind(w.get_block(BlockPos::new(at.x, at.y + 1, at.z))) == 1 {
            1.0
        } else {
            state_bits::fluid_amount(st) as f32 / 9.0
        };
        let mut still = false;
        match h.state {
            State::Flying if h.hooked.is_some() => {
                v = [0.0; 3];
                h.state = State::Hooked;
                still = true;
            }
            State::Flying if wet => {
                v = [v[0] * 0.3, v[1] * 0.2, v[2] * 0.3];
                h.state = State::Bobbing;
                still = true;
            }
            State::Flying => {
                if let Some(t) = self.hook_hits(g, &h, dim, p, v) {
                    match t {
                        Hit::Entity(t) => h.hooked = Some(t),
                        Hit::Block(d) => {
                            let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
                            if len >= 1.0e-5 {
                                v = v.map(|x| x / len * d);
                            } else {
                                v = [0.0; 3];
                            }
                        }
                    }
                }
            }
            State::Hooked => {
                still = true;
                match h.hooked.and_then(|t| hooked_at(g, dim, t)) {
                    Some(q) => p = q,
                    None => {
                        h.hooked = None;
                        h.state = State::Flying;
                    }
                }
            }
            State::Bobbing => {
                let w = g.world_for_mut(dim);
                let mut d = p[1] + v[1] - at.y as f64 - deep as f64;
                if d.abs() < 0.01 {
                    d += d.signum() * if d == 0.0 { 0.0 } else { 0.1 };
                }
                v = [v[0] * 0.9, v[1] - d * w.rand_f32() as f64 * 0.2, v[2] * 0.9];
                h.open_water = if h.nibble <= 0 && h.until_hooked <= 0 { true } else { h.open_water && h.out_of_water < 10 && open_water(w, at) };
                if wet {
                    h.out_of_water = (h.out_of_water - 1).max(0);
                    if h.biting {
                        v[1] -= 0.1 * (w.rand_f32() * w.rand_f32()) as f64;
                    }
                    self.catching(g, &mut h, dim, p, at, &mut v);
                } else {
                    h.out_of_water = (h.out_of_water + 1).min(10);
                }
            }
        }
        if !still {
            if !wet && !h.on_ground && h.hooked.is_none() {
                v[1] -= 0.03;
            }
            let w = g.world_for_mut(dim);
            let r = entity_move(w, &mut p, &mut v, (0.25, 0.25), false);
            h.on_ground = r.on_ground;
            // Projectile.updateRotation
            let flat = (v[0] * v[0] + v[2] * v[2]).sqrt();
            rot = (turn(rot.0, crate::mob::atan2(v[0], v[2]).to_degrees() as f32), turn(rot.1, crate::mob::atan2(v[1], flat).to_degrees() as f32));
            if h.state == State::Flying && (h.on_ground || r.horizontal_collision) {
                v = [0.0; 3];
            }
            v = v.map(|x| x * 0.92);
        }
        let e = &mut g.generic_entities[i];
        (e.x, e.y, e.z, e.vel) = (p[0], p[1], p[2], v);
        (e.yaw, e.pitch) = rot;
        e.age += 1;
        if let Some(o) = g.hooks.iter_mut().find(|o| o.id == id) {
            *o = h;
        }
        true
    }

    /// `ProjectileUtil.getHitResultOnMoveVector` with what a bobber can catch.
    fn hook_hits(&self, g: &TenantInner, h: &Hook, dim: Dimension, p: [f64; 3], v: [f64; 3]) -> Option<Hit> {
        let to = [p[0] + v[0], p[1] + v[1], p[2] + v[2]];
        let block = clip_blocks(g.world_for(dim)?, p, to).map(|b| b.loc);
        let end = block.unwrap_or(to);
        let around = Aabb::of_entity(p[0], p[1], p[2], 0.25, 0.25).expand_towards(v).inflate(1.0);
        let left = g.generic_entities.iter().find(|e| e.entity_id == h.id).is_some_and(|e| e.age > 2);
        let mut best: Option<(f64, i32)> = None;
        let mut look = |id: i32, b: Aabb| {
            if b.intersects(&around) {
                if let Some(q) = b.inflate(0.3).clip(p, end) {
                    let d = (0..3).map(|k| (q[k] - p[k]).powi(2)).sum::<f64>();
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, id));
                    }
                }
            }
        };
        for m in g.mobs.iter().filter(|m| m.dimension == dim && m.health > 0.0) {
            look(m.entity_id, super::dispenser::mob_box(m));
        }
        for o in g.players.values().filter(|o| o.dimension == dim && o.gamemode != 3 && !o.vitals.is_dead && (o.entity_id != h.owner || left)) {
            look(o.entity_id, super::player_move::bb(o));
        }
        for i in g.dropped_items.iter().filter(|i| i.dimension == dim) {
            look(i.entity_id, Aabb::of_entity(i.x, i.y, i.z, 0.25, 0.25));
        }
        for o in g.vehicles.iter().filter(|o| o.dimension == dim) {
            let d = &super::entity_data::VANILLA_ENTITY_TYPES[o.entity_type_id as usize];
            look(o.entity_id, Aabb::of_entity(o.x, o.y, o.z, d.width as f64, d.height as f64));
        }
        if let Some((_, id)) = best {
            return Some(Hit::Entity(id));
        }
        block.map(|b| Hit::Block((0..3).map(|k| (b[k] - p[k]).powi(2)).sum::<f64>().sqrt()))
    }

    /// `FishingHook.catchingFish`
    fn catching(&self, g: &mut TenantInner, h: &mut Hook, dim: Dimension, p: [f64; 3], at: BlockPos, v: &mut [f64; 3]) {
        let above = BlockPos::new(at.x, at.y + 1, at.z);
        let raining = g.raining(dim);
        let w = g.world_for_mut(dim);
        let mut n = 1;
        if w.rand_f32() < 0.25 && raining && atomic_world::behavior::raining_at(w, above) {
            n += 1;
        }
        if w.rand_f32() < 0.5 && !(dim.is_overworld() && w.light_at(above).0 >= 15) {
            n -= 1;
        }
        let surface = p[1].floor() + 1.0;
        let water = |w: &TenantWorld, x: f64, z: f64| is_instance(w.get_block(block_at([x, surface - 1.0, z])), BlockClass::LiquidBlock)
            && state_bits::fluid_kind(w.get_block(block_at([x, surface - 1.0, z]))) == 1;
        if h.nibble > 0 {
            h.nibble -= 1;
            if h.nibble <= 0 {
                (h.until_lured, h.until_hooked) = (0, 0);
                h.biting = false;
            }
        } else if h.until_hooked > 0 {
            h.until_hooked -= n;
            if h.until_hooked > 0 {
                h.angle += triangle(w, 0.0, 9.188) as f32;
                let (sin, cos) = h.angle.to_radians().sin_cos();
                let (x, z) = (p[0] + (sin * h.until_hooked as f32 * 0.1) as f64, p[2] + (cos * h.until_hooked as f32 * 0.1) as f64);
                if water(w, x, z) {
                    let bubble = w.rand_f32() < 0.15;
                    if bubble {
                        self.send_particles(g, dim, "bubble", [x, surface - 0.1, z], 1, [sin, 0.1, cos], 0.0);
                    }
                    let (a, b) = (sin * 0.04, cos * 0.04);
                    self.send_particles(g, dim, "fishing", [x, surface, z], 0, [b, 0.01, -a], 1.0);
                    self.send_particles(g, dim, "fishing", [x, surface, z], 0, [-b, 0.01, a], 1.0);
                }
            } else {
                let pitch = 1.0 + (w.rand_f32() - w.rand_f32()) * 0.4;
                h.nibble = 20 + w.rand_int(21) as i32;
                let dip = between(w, 0.6, 1.0);
                g.play_sound(dim, (p[0], p[1], p[2]), "entity.fishing_bobber.splash", 6, 0.25, pitch, None, self.compression());
                for kind in ["bubble", "fishing"] {
                    self.send_particles(g, dim, kind, [p[0], p[1] + 0.5, p[2]], 6, [0.25, 0.0, 0.25], 0.2);
                }
                h.biting = true;
                v[1] = (-0.4 * dip) as f64;
            }
        } else if h.until_lured > 0 {
            h.until_lured -= n;
            let left = h.until_lured;
            let mut chance = 0.15;
            if left < 20 {
                chance += (20 - left) as f32 * 0.05;
            } else if left < 40 {
                chance += (40 - left) as f32 * 0.02;
            } else if left < 60 {
                chance += (60 - left) as f32 * 0.01;
            }
            if w.rand_f32() < chance {
                let a = between(w, 0.0, 360.0).to_radians();
                let d = between(w, 25.0, 60.0);
                let (x, z) = (p[0] + (a.sin() * d) as f64 * 0.1, p[2] + (a.cos() * d) as f64 * 0.1);
                if water(w, x, z) {
                    let n = 2 + w.rand_int(2) as i32;
                    self.send_particles(g, dim, "splash", [x, surface, z], n, [0.1, 0.0, 0.1], 0.0);
                }
            }
            if h.until_lured <= 0 {
                let w = g.world_for_mut(dim);
                h.angle = between(w, 0.0, 360.0);
                h.until_hooked = 20 + w.rand_int(61) as i32;
            }
        } else {
            h.until_lured = 100 + w.rand_int(501) as i32;
            h.until_lured -= if h.lure >= 600 { h.until_lured - 1 } else { h.lure };
        }
    }
}

enum Hit {
    Entity(i32),
    /// How far away
    Block(f64),
}

/// Where a bobber hangs on what it caught.
fn hooked_at(g: &TenantInner, dim: Dimension, id: i32) -> Option<[f64; 3]> {
    if let Some(b) = super::riding::body(g, id) {
        let gone = g.mobs.iter().any(|m| m.entity_id == id && m.health <= 0.0);
        return (b.dim == dim && !gone).then_some([b.pos[0], b.pos[1] + b.h * 0.8, b.pos[2]]);
    }
    g.dropped_items.iter().find(|i| i.entity_id == id && i.dimension == dim).map(|i| [i.x, i.y + 0.2, i.z])
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_world::section::SectionInterner;

    #[test]
    fn open_water_needs_room() {
        let i = SectionInterner::new();
        let mut w = TenantWorld::flat(1);
        let water = atomic_data::default_state_by_name("water").unwrap();
        for y in 78..=80 {
            for x in 0..8 {
                for z in 0..8 {
                    w.set_block_raw(BlockPos::new(x, y, z), water, &i);
                }
            }
        }
        let at = BlockPos::new(4, 80, 4);
        assert!(open_water(&w, at));
        w.set_block_raw(BlockPos::new(3, 81, 4), atomic_data::default_state_by_name("lily_pad").unwrap(), &i);
        assert!(open_water(&w, at));
        w.set_block_raw(BlockPos::new(3, 79, 4), atomic_data::default_state_by_name("stone").unwrap(), &i);
        assert!(!open_water(&w, at));
    }
}
