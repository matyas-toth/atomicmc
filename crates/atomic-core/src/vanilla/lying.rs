//! Things that lie around: items that come together, get out of blocks, burn and break, and the
//! same for experience.

use crate::mob_ai::{DroppedItemEntity, ExperienceOrbEntity};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::living::damage_id;
use atomic_data::{block_def_for_state, state_bits};
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{clip_blocks, Aabb};
use atomic_world::sculk::Event;

/// An age that never grows (`INFINITE_LIFETIME`).
pub const FOREVER: i16 = i16::MIN;
/// `INFINITE_PICKUP_DELAY`
const NEVER: u16 = 32767;
pub const LIFETIME: i16 = 6000;
/// Points of health an item starts with.
pub const HEALTH: i16 = 5;

/// `ItemStack.canBeHurtBy`
pub fn can_be_hurt(s: &ItemStack, dtype: i32) -> bool {
    let has = |t: &str| crate::vanilla::damage_data::has_tag(dtype, t);
    if let Some(c) = s.component("damage_resistant") {
        // {types:"#minecraft:is_fire"}
        let t: String = c.split('#').nth(1).unwrap_or("").trim_start_matches("minecraft:").chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        return !has(&t);
    }
    match item_name(s.item_id) {
        n if n.starts_with("netherite") || n == "ancient_debris" => !has("is_fire"),
        "nether_star" => !has("is_explosion"),
        _ => true,
    }
}

impl DroppedItemEntity {
    /// `isMergable`
    fn may_merge(&self) -> bool {
        let n = self.item.count;
        n > 0 && n < self.item.max_stack_size() && self.pickup_delay != NEVER && self.age_ticks != FOREVER && self.age_ticks < LIFETIME
    }

    pub fn bb(&self) -> Aabb {
        Aabb::of_entity(self.x, self.y, self.z, 0.25, 0.25)
    }
}

/// `Entity.moveTowardsClosestSpace`: the way out of whatever it is stuck in.
pub fn nudge_out(world: &TenantWorld, at: [f64; 3], v: &mut [f64; 3], r: f32) {
    let b = at.map(|x| x.floor() as i32);
    let mut best = (f64::MAX, 1, 1.0f32);
    for (axis, dir) in [(2, -1), (2, 1), (0, -1), (0, 1), (1, 1)] {
        let mut q = b;
        q[axis] += dir;
        if atomic_data::collision_boxes(world.get_block(BlockPos::new(q[0], q[1], q[2]))) == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]] {
            continue;
        }
        let off = at[axis] - b[axis] as f64;
        let d = if dir > 0 { 1.0 - off } else { off };
        if d < best.0 {
            best = (d, axis, dir as f32);
        }
    }
    *v = v.map(|x| x * 0.75);
    v[best.1] = (best.2 * (r * 0.2 + 0.1)) as f64;
}

/// `ExperienceOrb.scanForMerges`
pub fn merge_orbs(l: &mut [ExperienceOrbEntity]) {
    for i in 0..l.len() {
        if l[i].tick_count % 20 != 1 || l[i].count <= 0 {
            continue;
        }
        let b = Aabb::of_entity(l[i].x, l[i].y, l[i].z, 0.5, 0.5).inflate(0.5);
        for k in 0..l.len() {
            let (me, o) = (&l[i], &l[k]);
            let like = o.count > 0 && o.value == me.value && (o.entity_id - me.entity_id) % 40 == 0 && o.dimension == me.dimension;
            if k == i || !like || !b.intersects(&Aabb::of_entity(o.x, o.y, o.z, 0.5, 0.5)) {
                continue;
            }
            let (n, age) = (std::mem::take(&mut l[k].count), l[k].age);
            l[i].count += n;
            l[i].age = l[i].age.min(age);
        }
    }
}

/// What a block does to a thing in it: damage of a kind, and how long it burns afterwards.
#[derive(Clone, Copy)]
pub(crate) struct Pain {
    pub kind: &'static str,
    pub amount: i16,
    fire: i16,
}

fn pain(st: u16) -> Option<Pain> {
    let p = |kind, amount, fire| Some(Pain { kind, amount, fire });
    if state_bits::fluid_kind(st) == 2 {
        return p("lava", 4, 300);
    }
    match block_def_for_state(st).name {
        "fire" => p("in_fire", 1, 160),
        "soul_fire" => p("in_fire", 2, 160),
        "cactus" => p("cactus", 1, 0),
        _ => None,
    }
}

/// What hurts a thing on its way from `a` to `b`.
pub(crate) fn pains(w: &TenantWorld, a: [f64; 3], b: [f64; 3], size: (f64, f64)) -> Vec<Pain> {
    let mut out: Vec<Pain> = Vec::new();
    let (p, q) = (Aabb::of_entity(a[0], a[1], a[2], size.0, size.1), Aabb::of_entity(b[0], b[1], b[2], size.0, size.1));
    let lo = [0, 1, 2].map(|k| p.min[k].min(q.min[k]) + 1.0e-5);
    let hi = [0, 1, 2].map(|k| p.max[k].max(q.max[k]) - 1.0e-5);
    if (0..3).any(|k| hi[k] - lo[k] > 8.0) {
        return out;
    }
    let r = |k: usize| lo[k].floor() as i32..=hi[k].floor() as i32;
    for x in r(0) {
        for y in r(1) {
            for z in r(2) {
                let st = w.get_block(BlockPos::new(x, y, z));
                let Some(p) = pain(st) else { continue };
                // Lava is only as high as it is, and burns but once.
                let below = p.kind == "lava" && lo[1] >= y as f64 + state_bits::fluid_amount(st) as f64 / 9.0;
                if !below && (p.kind == "cactus" || !out.iter().any(|o| o.kind == p.kind)) {
                    out.push(p);
                }
            }
        }
    }
    out
}

impl TenantRuntime {
    /// `ItemEntity.mergeWithNeighbours`; `taken` are on their way into an inventory.
    pub(crate) fn merge_items(&self, g: &mut TenantInner, i: usize, taken: impl Fn(usize) -> bool) {
        let me = &g.dropped_items[i];
        if !me.may_merge() || taken(i) {
            return;
        }
        let (dim, at, id, b) = (me.dimension, [me.x, me.y, me.z], me.entity_id, me.bb());
        let b = Aabb { min: [b.min[0] - 0.5, b.min[1], b.min[2] - 0.5], max: [b.max[0] + 0.5, b.max[1], b.max[2] + 0.5] };
        let owner = |g: &TenantInner, id: i32| g.extra_nbt(id).and_then(|n| n.get("Owner")).cloned();
        for k in 0..g.dropped_items.len() {
            let (me, o) = (&g.dropped_items[i], &g.dropped_items[k]);
            if k == i || o.dimension != dim || !o.may_merge() || !o.bb().intersects(&b) || taken(k) {
                continue;
            }
            let fits = me.item.count as u16 + o.item.count as u16 <= me.item.max_stack_size() as u16 && me.item.can_stack_with(&o.item);
            let apart = g.world_for(dim).is_some_and(|w| clip_blocks(w, at, [o.x, o.y, o.z]).is_some());
            if !fits || apart || owner(g, id) != owner(g, o.entity_id) {
                continue;
            }
            // The smaller one goes into the bigger one.
            let (to, from) = if o.item.count < me.item.count { (i, k) } else { (k, i) };
            let f = &mut g.dropped_items[from];
            let (n, wait, age) = (std::mem::take(&mut f.item.count), f.pickup_delay, f.age_ticks);
            let t = &mut g.dropped_items[to];
            t.item.count += n;
            t.pickup_delay = t.pickup_delay.max(wait);
            t.age_ticks = t.age_ticks.min(age);
            if from == i {
                return;
            }
        }
    }

    /// `ItemStack.onDestroyed`: a box or a bundle leaves behind what is in it.
    pub(crate) fn spill(&self, g: &mut TenantInner, i: usize) {
        let it = &g.dropped_items[i];
        let (dim, at, s) = (it.dimension, [it.x, it.y, it.z], it.item);
        let l = if super::bundles::is_bundle(&s) {
            super::bundles::inside(&s).unwrap_or_default()
        } else if atomic_data::default_state_by_name(item_name(s.item_id)).is_some() {
            s.extra().map(|x| x.container_items.iter().map(|i| i.item).collect()).unwrap_or_default()
        } else {
            return;
        };
        for s in l {
            self.spawn_dropped_item_locked(g, dim, s, at[0], at[1], at[2]);
            if let Some(i) = g.dropped_items.last_mut() {
                i.pickup_delay = 0;
            }
        }
    }

    /// What blocks and its own fire do to an item that came from `from`, if it moved; false when
    /// there is nothing left of it.
    pub(crate) fn item_suffers(&self, g: &mut TenantInner, i: usize, from: Option<[f64; 3]>) -> bool {
        let it = &g.dropped_items[i];
        let (dim, id, item, ticks) = (it.dimension, it.entity_id, it.item, it.tick_count);
        let (mut health, mut fire) = (it.health, it.fire);
        let at = [it.x, it.y, it.z];
        let burns = can_be_hurt(&item, damage_id("in_fire"));
        let (mut hits, mut hiss) = (0, false);
        if fire > 0 {
            if burns && fire % 20 == 0 && it.lava_h <= 0.0 {
                health -= 1;
                hits += 1;
            }
            fire = if burns { fire - 1 } else { 0 };
        }
        let all = g.world_for(dim).zip(from).map_or(Vec::new(), |(w, from)| pains(w, from, at, (0.25, 0.25)));
        for p in all {
            if health <= 0 || !can_be_hurt(&item, damage_id(p.kind)) {
                continue;
            }
            if burns {
                fire = fire.max(p.fire);
            }
            health -= p.amount;
            hits += 1;
            hiss |= p.kind == "lava" && (health <= 0 || ticks % 10 == 0);
        }
        let it = &mut g.dropped_items[i];
        it.health = health;
        it.fire = if it.in_water { 0 } else { fire };
        for _ in 0..hits {
            g.game_event(dim, Event::EntityDamage, at, id, 0);
        }
        if hiss {
            let pitch = 2.0 + g.world_for_mut(dim).rand_f32() * 0.4;
            g.play_sound(dim, (at[0], at[1], at[2]), "entity.generic.burn", 8, 0.4, pitch, None, self.compression());
        }
        if health <= 0 {
            self.spill(g, i);
        }
        health > 0
    }

    /// The same for an orb.
    pub(crate) fn orb_suffers(&self, g: &mut TenantInner, i: usize, from: [f64; 3]) -> bool {
        let o = &g.xp_orbs[i];
        let all = g.world_for(o.dimension).map_or(Vec::new(), |w| pains(w, from, [o.x, o.y, o.z], (0.5, 0.5)));
        let o = &mut g.xp_orbs[i];
        if o.fire > 0 {
            o.health -= (o.fire % 20 == 0) as i16;
            o.fire -= 1;
        }
        for p in all {
            o.health -= p.amount;
            o.fire = o.fire.max(p.fire);
        }
        o.health > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vanilla::living::damage_id;

    #[test]
    fn things_withstand_what_they_should() {
        let hurt = |item: &str, by: &str| {
            let id = atomic_data::item_id_by_name(item).unwrap();
            can_be_hurt(&ItemStack::new(id as i32, 1), damage_id(by))
        };
        for by in ["explosion", "player_explosion", "fireworks", "bad_respawn_point"] {
            assert!(!hurt("nether_star", by) && hurt("netherite_ingot", by) && hurt("stone", by), "{by}");
        }
        for by in ["lava", "in_fire", "on_fire"] {
            assert!(!hurt("netherite_ingot", by) && hurt("nether_star", by) && hurt("stone", by), "{by}");
        }
    }
}
