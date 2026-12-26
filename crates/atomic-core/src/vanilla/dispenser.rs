//! `DispenserBlock`, `DropperBlock` and the `DispenseItemBehavior`s, plus the golems and withers
//! that get built from blocks.

use atomic_world::sculk::Event;
use super::container::{one, rel, shrunk};
use super::entity_tick::triangle;
use super::nbt::{Compound, Tag};
use crate::inventory::BlockEntityState;
use crate::mob_ai::{ArrowProjectile, ProjectileKind};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::BlockClass as C;
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::types::BlockPos;
use atomic_world::fluids::{self, Fluid};
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{self, Aabb};
use atomic_world::vredstone::{self as eng, tagged, Dir};
use atomic_world::{behavior, blocks, bonemeal, Dimension};

const LIMIT: i32 = 512;

fn name(s: &ItemStack) -> &'static str {
    if s.is_empty() {
        "air"
    } else {
        item_name(s.item_id)
    }
}

fn name_of(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn prop(st: u16, k: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, k)
}

fn with(st: u16, k: &str, v: &str) -> u16 {
    atomic_data::block_state::with_property(st, k, v).unwrap_or(st)
}

fn item(n: &str) -> ItemStack {
    atomic_data::item_id_by_name(n).map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, 1))
}

fn default_state(n: &str) -> u16 {
    atomic_data::default_state_by_name(n).unwrap_or(0)
}

/// The block doing it: position, direction and what is in front.
#[derive(Clone, Copy)]
struct Source {
    dim: Dimension,
    pos: BlockPos,
    dir: Dir,
    front: BlockPos,
}

impl Source {
    /// Yaw of an entity looking away from the dispenser.
    fn yaw(&self) -> f32 {
        match self.dir {
            Dir::North => 180.0,
            Dir::West => 90.0,
            Dir::East => 270.0,
            _ => 0.0,
        }
    }

    fn at(&self, d: f64) -> [f64; 3] {
        let o = self.dir.offset();
        [self.pos.x as f64 + 0.5 + o.0 as f64 * d, self.pos.y as f64 + 0.5 + o.1 as f64 * d, self.pos.z as f64 + 0.5 + o.2 as f64 * d]
    }
}

/// Item left in the slot and the level event to play.
type Done = (ItemStack, i32);

impl TenantRuntime {
    /// `DispenserBlock.dispenseFrom` and `DropperBlock.dispenseFrom`
    pub(crate) fn dispense_from(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let st = g.world_for_mut(dim).get_block(pos);
        let kind = name_of(st);
        if kind == "crafter" {
            return self.craft_block(g, dim, pos, st);
        }
        if kind != "dispenser" && kind != "dropper" {
            return;
        }
        self.unpack_loot(g, dim, pos, None);
        self.ensure_block_entity(g, dim, pos);
        let comp = self.compression();
        let dir = prop(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::North);
        let src = Source { dim, pos, dir, front: rel(pos, dir) };
        let Some(BlockEntityState::Dispenser(d)) = g.block_entities.get(&(dim, pos)) else { return };
        let items = d.slots;
        let Some(slot) = self.random_slot(g, dim, &items) else {
            g.level_event(dim, 1001, pos, 0, false, comp);
            g.game_event(dim, Event::BlockActivate, super::sculk::mid(pos), -1, st);
            return;
        };
        let s = items[slot];
        let left = if kind == "dropper" {
            match self.drop_into(g, dim, pos, dir, &s) {
                Some(left) => left,
                None => self.dispense_default(g, &src, &s),
            }
        } else {
            let (left, event) = self.dispense(g, &src, s);
            g.level_event(dim, event, pos, 0, false, comp);
            g.level_event(dim, 2000, pos, dir as i32, false, comp);
            left
        };
        if let Some(BlockEntityState::Dispenser(d)) = g.block_entities.get_mut(&(dim, pos)) {
            d.slots[slot] = left;
        }
        g.survival_dirty = true;
        let interner = self.interner.clone();
        self.block_entity_changed_locked(g, dim, pos, &interner);
    }

    /// `DefaultDispenseItemBehavior.dispense` with its own sound and smoke.
    fn dispense_default(&self, g: &mut TenantInner, src: &Source, s: &ItemStack) -> ItemStack {
        self.throw_from(g, src.dim, src.pos, src.dir, one(s));
        let comp = self.compression();
        g.level_event(src.dim, 1000, src.pos, 0, false, comp);
        g.level_event(src.dim, 2000, src.pos, src.dir as i32, false, comp);
        shrunk(s, 1)
    }

    /// Just the item, as `super.execute` does.
    fn throw_one(&self, g: &mut TenantInner, src: &Source, s: &ItemStack) -> ItemStack {
        self.throw_from(g, src.dim, src.pos, src.dir, one(s));
        shrunk(s, 1)
    }

    /// `consumeWithRemainder`
    fn with_remainder(&self, g: &mut TenantInner, src: &Source, s: &ItemStack, rest: ItemStack) -> ItemStack {
        let left = shrunk(s, 1);
        if left.is_empty() {
            return rest;
        }
        // addToInventoryOrDispense: what the dispenser cannot take is thrown
        if let Some(BlockEntityState::Dispenser(d)) = g.block_entities.get_mut(&(src.dim, src.pos)) {
            let max = rest.max_stack_size();
            if let Some(slot) = d.slots.iter_mut().find(|i| i.is_empty() || i.can_stack_with(&rest) && i.count < max) {
                *slot = if slot.is_empty() { rest } else { ItemStack { count: slot.count + 1, ..rest } };
                return left;
            }
        }
        self.dispense_default(g, src, &rest);
        left
    }

    fn dispense(&self, g: &mut TenantInner, src: &Source, s: ItemStack) -> Done {
        let Source { dim, pos, dir, front } = *src;
        let interner = self.interner.clone();
        let n = name(&s);
        let st = g.world_for_mut(dim).get_block(front);
        let optional = |ok: bool| if ok { 1000 } else { 1001 };
        let entity = |g: &mut TenantInner, kind: &str, at: [f64; 3], yaw: f32| {
            let mut nbt = Compound::new();
            nbt.put("Rotation", Tag::List(vec![Tag::Float(yaw), Tag::Float(0.0)]));
            let before = self.alloc_entity_id();
            self.summon_entity(g, dim, kind, (at[0], at[1], at[2]), &nbt);
            self.dress_entity(g, before + 1, &s, None);
        };
        if let Some(event) = self.dispense_projectile(g, src, &s) {
            return (shrunk(&s, 1), event);
        }
        if let Some(kind) = n.strip_suffix("_spawn_egg") {
            let y = front.y as f64 + if dir == Dir::Up { 0.0 } else { spawn_height(g.world_for_mut(dim), front) };
            let own = super::be_nbt::egg_kind(&s);
            let kind = own.as_deref().unwrap_or(kind);
            if let Some(id) = self.spawn_from_item(g, dim, kind, (front.x as f64 + 0.5, y, front.z as f64 + 0.5), &Compound::new()) {
                self.dress_entity(g, id, &s, None);
            }
            return (shrunk(&s, 1), 1000);
        }
        if n.ends_with("_boat") || n.ends_with("_raft") {
            let half = 1.375 / 2.0;
            let o = dir.offset();
            let c = src.at(0.0);
            let wet = |p: BlockPos, g: &mut TenantInner| Fluid::of(g.world_for_mut(dim).get_block(p)).kind == fluids::WATER;
            let up = if wet(front, g) {
                1.0
            } else if blocks::is_air(st) && wet(rel(front, Dir::Down), g) {
                0.0
            } else {
                return (self.dispense_default(g, src, &s), 1000);
            };
            let d = 0.5625 + half;
            let at = [c[0] + o.0 as f64 * d, c[1] + o.1 as f64 * 1.125 + up, c[2] + o.2 as f64 * d];
            entity(g, n, at, src.yaw());
            return (shrunk(&s, 1), 1000);
        }
        if n == "minecart" || n.ends_with("_minecart") {
            let slope = |st: u16| prop(st, "shape").is_some_and(|v| v.starts_with("ascending"));
            let below = g.world_for_mut(dim).get_block(rel(front, Dir::Down));
            let up = if tagged(st, "rails") {
                if slope(st) {
                    0.6
                } else {
                    0.1
                }
            } else if blocks::is_air(st) && tagged(below, "rails") {
                if dir != Dir::Down && slope(below) {
                    -0.4
                } else {
                    -0.9
                }
            } else {
                return (self.dispense_default(g, src, &s), 1000);
            };
            let o = dir.offset();
            let c = src.at(0.0);
            let at = [c[0] + o.0 as f64 * 1.125, c[1].floor() + o.1 as f64 + up, c[2] + o.2 as f64 * 1.125];
            entity(g, n, at, 0.0);
            if n.ends_with("minecart") {
                g.block_event(dim, Event::EntityPlace, pos, -1);
            }
            return (shrunk(&s, 1), 1000);
        }
        if n.ends_with("shulker_box") {
            let below = g.world_for_mut(dim).get_block(rel(front, Dir::Down));
            let face = if blocks::is_air(below) { dir } else { Dir::Up };
            let ok = atomic_data::state_bits::replaceable(st) && {
                let b = Aabb {
                    min: [front.x as f64, front.y as f64, front.z as f64],
                    max: [front.x as f64 + 1.0, front.y as f64 + 1.0, front.z as f64 + 1.0],
                };
                self.living_in(g, dim, &b).is_empty()
            };
            if ok {
                self.set_state(g, dim, &interner, front, with(default_state(n), "facing", face.name()), 11);
                self.placed_block_entity(g, dim, front, default_state(n), &one(&s), None);
                g.play_sound(dim, centre(front), "block.stone.place", 4, 1.0, 0.8, None, self.compression());
                return (shrunk(&s, 1), 1000);
            }
            return (s, 1001);
        }
        match n {
            "armor_stand" => {
                let y = front.y as f64;
                entity(g, "armor_stand", [front.x as f64 + 0.5, y, front.z as f64 + 0.5], src.yaw());
                g.block_event(dim, Event::EntityPlace, front, -1);
                (shrunk(&s, 1), 1000)
            }
            "lava_bucket" | "water_bucket" | "powder_snow_bucket" | "cod_bucket" | "salmon_bucket" | "pufferfish_bucket"
            | "tropical_fish_bucket" | "axolotl_bucket" | "tadpole_bucket" => {
                if !self.empty_bucket(g, dim, front, n) {
                    return (self.dispense_default(g, src, &s), 1000);
                }
                if let Some(kind) = n.strip_suffix("_bucket").filter(|k| !matches!(*k, "lava" | "water" | "powder_snow")) {
                    self.spawn_from_item(g, dim, kind, (front.x as f64 + 0.5, front.y as f64, front.z as f64 + 0.5), &Compound::new());
                }
                (self.with_remainder(g, src, &s, item("bucket")), 1000)
            }
            "bucket" => match self.fill_bucket(g, dim, front, st) {
                Some(full) => {
                    g.block_event(dim, Event::FluidPickup, front, -1);
                    (self.with_remainder(g, src, &s, item(full)), 1000)
                }
                None => (self.throw_one(g, src, &s), 1000),
            },
            "flint_and_steel" => {
                let lights = match atomic_data::block_class(st) {
                    C::CampfireBlock | C::CandleBlock => prop(st, "lit") == Some("false") && prop(st, "waterlogged") != Some("true"),
                    C::CandleCakeBlock => prop(st, "lit") == Some("false"),
                    _ => false,
                };
                let mut ok = true;
                if self.fire_fits(g, dim, front, dir) {
                    let fire = behavior::fire_state(g.world_for_mut(dim), front);
                    self.set_state(g, dim, &interner, front, fire, 3);
                    g.block_event(dim, Event::BlockPlace, front, -1);
                } else if lights {
                    self.set_state(g, dim, &interner, front, with(st, "lit", "true"), 3);
                    g.block_event(dim, Event::BlockChange, front, -1);
                } else if name_of(st) == "tnt" && g.gamerules.get_bool(super::gamerules::rule::TNT_EXPLODES) {
                    self.prime_tnt(g, dim, front);
                    self.set_state(g, dim, &interner, front, blocks::AIR, 3);
                } else {
                    ok = false;
                }
                let mut left = s;
                if ok {
                    left.apply_durability_damage(1, g.world_for_mut(dim).rand_u64());
                }
                (left, optional(ok))
            }
            "bone_meal" => {
                let ok = self.world_act(g, dim, &interner, |w, cx| {
                    bonemeal::grow_crop(w, cx, front) || bonemeal::grow_water_plant(w, cx, front, None, true)
                });
                if ok {
                    g.level_event(dim, 1505, front, 15, false, self.compression());
                }
                (if ok { shrunk(&s, 1) } else { s }, optional(ok))
            }
            "tnt" => {
                if !g.gamerules.get_bool(super::gamerules::rule::TNT_EXPLODES) {
                    return (s, 1001);
                }
                self.prime_tnt(g, dim, front);
                g.block_event(dim, Event::EntityPlace, front, -1);
                (shrunk(&s, 1), 1000)
            }
            "wither_skeleton_skull" => {
                let w = g.world_for_mut(dim);
                let ready = blocks::is_air(st) && front.y >= dim.min_y() + 2 && find(w, front, &["   ", "###", "~#~"], &wither_part).is_some();
                if ready && g.settings.difficulty > 0 {
                    let rot = match dir {
                        Dir::South => "0",
                        Dir::West => "4",
                        Dir::East => "12",
                        Dir::North => "8",
                        _ => "0",
                    };
                    self.set_state(g, dim, &interner, front, with(default_state(n), "rotation", rot), 3);
                    self.placed_block_entity(g, dim, front, default_state(n), &one(&s), None);
                    self.build_wither(g, dim, front);
                    g.block_event(dim, Event::BlockPlace, front, -1);
                    return (shrunk(&s, 1), 1000);
                }
                self.dispense_equipment(g, src, &s, false)
            }
            "carved_pumpkin" => {
                let w = g.world_for_mut(dim);
                let ready = blocks::is_air(st)
                    && (find(w, front, &[" ", "#", "#"], &snow_part).is_some() || find(w, front, &["~ ~", "###", "~#~"], &iron_part).is_some());
                if ready {
                    self.set_state(g, dim, &interner, front, default_state(n), 3);
                    g.block_event(dim, Event::BlockPlace, front, -1);
                    return (shrunk(&s, 1), 1000);
                }
                self.dispense_equipment(g, src, &s, false)
            }
            "glass_bottle" => {
                if tagged(st, "beehives") && prop(st, "honey_level") == Some("5") {
                    self.set_state(g, dim, &interner, front, with(st, "honey_level", "0"), 3);
                    self.release_bees(g, dim, front, crate::mob::bees::Release::Released, None);
                    g.block_event(dim, Event::FluidPickup, pos, -1);
                    (self.with_remainder(g, src, &s, item("honey_bottle")), 1000)
                } else if Fluid::of(st).kind == fluids::WATER {
                    g.block_event(dim, Event::FluidPickup, pos, -1);
                    let water = atomic_data::POTIONS.iter().position(|p| p.name == "water").unwrap_or(0) as u8;
                    (self.with_remainder(g, src, &s, ItemStack::new_potion(item("potion").item_id, water)), 1000)
                } else {
                    (self.throw_one(g, src, &s), 1001)
                }
            }
            "glowstone" => {
                if name_of(st) != "respawn_anchor" {
                    return (self.throw_one(g, src, &s), 1000);
                }
                let charges: i32 = prop(st, "charges").and_then(|v| v.parse().ok()).unwrap_or(0);
                if charges >= 4 {
                    return (s, 1001);
                }
                self.set_state(g, dim, &interner, front, with(st, "charges", &(charges + 1).to_string()), 3);
                self.sound_at(g, dim, front, "block.respawn_anchor.charge");
                (shrunk(&s, 1), 1000)
            }
            "shears" => {
                let mut ok = false;
                if tagged(st, "beehives") && prop(st, "honey_level") == Some("5") {
                    self.sound_at(g, dim, front, "block.beehive.shear");
                    self.pop_resource(g, dim, front, ItemStack { count: 3, ..item("honeycomb") });
                    self.set_state(g, dim, &interner, front, with(st, "honey_level", "0"), 3);
                    self.release_bees(g, dim, front, crate::mob::bees::Release::Released, None);
                    g.block_event(dim, Event::Shear, front, -1);
                    ok = true;
                } else {
                    let b = block_box(front);
                    let mob = g.mobs.iter().find(|m| m.dimension == dim && m.health > 0.0 && self.can_shear(m) && mob_box(m).intersects(&b));
                    if let Some(id) = mob.map(|m| m.entity_id) {
                        self.shear(g, id, 4, s, None);
                        g.block_event(dim, Event::Shear, front, -1);
                        ok = true;
                    }
                }
                let mut left = s;
                if ok {
                    left.apply_durability_damage(1, g.world_for_mut(dim).rand_u64());
                }
                (left, optional(ok))
            }
            "brush" => {
                let b = block_box(front);
                let found = g.mobs.iter().find(|m| m.dimension == dim && m.def().name == "armadillo" && !m.is_baby && mob_box(m).intersects(&b));
                let Some(id) = found.map(|m| m.entity_id) else { return (s, 1001) };
                self.brush_armadillo(g, id);
                let mut left = s;
                left.apply_durability_damage(16, g.world_for_mut(dim).rand_u64());
                (left, 1000)
            }
            "honeycomb" => match atomic_data::wax_copper_state(st) {
                Some(ns) => {
                    self.set_state(g, dim, &interner, front, ns, 3);
                    g.level_event(dim, 3003, front, 0, false, self.compression());
                    (shrunk(&s, 1), 1000)
                }
                None => (self.throw_one(g, src, &s), 1000),
            },
            "potion" => {
                let water = s.potion().is_some_and(|p| atomic_data::POTIONS[p as usize].name == "water");
                if !water || !tagged(st, "convertable_to_mud") {
                    return (self.dispense_default(g, src, &s), 1000);
                }
                for _ in 0..5 {
                    let w = g.world_for_mut(dim);
                    let at = [pos.x as f64 + w.rand_f64(), pos.y as f64 + 1.0, pos.z as f64 + w.rand_f64()];
                    self.send_particles(g, dim, "splash", at, 1, [0.0; 3], 1.0);
                }
                self.sound_at(g, dim, pos, "item.bottle.empty");
                g.block_event(dim, Event::FluidPlace, pos, -1);
                self.set_state(g, dim, &interner, front, default_state("mud"), 3);
                (self.with_remainder(g, src, &s, item("glass_bottle")), 1000)
            }
            _ if super::traits::equippable(&s).is_some_and(|e| e.dispensable) => self.dispense_equipment(g, src, &s, true),
            _ => (self.throw_one(g, src, &s), 1000),
        }
    }

    /// `ProjectileDispenseBehavior`: the level event when the item is one that flies.
    fn dispense_projectile(&self, g: &mut TenantInner, src: &Source, s: &ItemStack) -> Option<i32> {
        let o = src.dir.offset();
        self.shoot_item(g, src.dim, [src.at(0.7), src.at(1.0), src.at(0.50001)], [o.0 as f64, o.1 as f64, o.2 as f64], s, -1)
    }

    /// The same for items that come out of the air; false when it is none that flies.
    pub(crate) fn shoot_down(&self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], s: &ItemStack, by: i32) -> bool {
        let Some(event) = self.shoot_item(g, dim, [at; 3], [0.0, -1.0, 0.0], s, by) else { return false };
        // Those with a sound of their own
        if matches!(event, 1018 | 1051 | 1004) {
            g.level_event(dim, event, BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32), 0, false, self.compression());
        }
        true
    }

    /// `ProjectileItem.asProjectile` and `Projectile.shoot`; `from` for what is thrown, what flies
    /// by itself and rockets.
    fn shoot_item(&self, g: &mut TenantInner, dim: Dimension, from: [[f64; 3]; 3], look: [f64; 3], s: &ItemStack, by: i32) -> Option<i32> {
        let n = name(s);
        let (kind, power, spread, event) = match n {
            "arrow" | "tipped_arrow" | "spectral_arrow" => (ProjectileKind::Arrow { punch: 0, flame: false, pierce_left: 0 }, 1.1, 6.0, 1002),
            "egg" | "blue_egg" | "brown_egg" => (ProjectileKind::Egg, 1.1, 6.0, 1002),
            "snowball" => (ProjectileKind::Snowball, 1.1, 6.0, 1002),
            "experience_bottle" => (ProjectileKind::ExperienceBottle, 1.1 * 1.25, 3.0, 1002),
            "splash_potion" => (ProjectileKind::Potion { lingering: false }, 1.1 * 1.25, 3.0, 1002),
            "lingering_potion" => (ProjectileKind::Potion { lingering: true }, 1.1 * 1.25, 3.0, 1002),
            "fire_charge" => (ProjectileKind::SmallFireball, 1.0, 0.0, 1018),
            "wind_charge" => (ProjectileKind::WindCharge, 1.0, 0.0, 1051),
            "firework_rocket" => {
                let at = from[2];
                let w = g.world_for_mut(dim);
                let v = look.map(|d| (d + triangle(w, 0.0172275)) * 0.5);
                self.launch_firework(g, dim, at, s, None, Some(v));
                return Some(1004);
            }
            _ => return None,
        };
        let w = g.world_for_mut(dim);
        let (at, v) = if spread == 0.0 {
            let mut v = look.map(|d| d + triangle(w, 0.114_850_000_000_000_01));
            if n == "fire_charge" {
                // AbstractHurtingProjectile: accelerationPower along the direction
                let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                v = v.map(|c| c / l * 0.1);
            }
            (from[1], v)
        } else {
            (from[0], look.map(|d| (d + triangle(w, 0.0172275 * spread)) * power))
        };
        let damage = if matches!(kind, ProjectileKind::Arrow { .. }) { 2.0 } else { 0.0 };
        let mut a = ArrowProjectile::new(dim, kind, at, v, damage);
        a.shooter_id = by;
        a.item = one(s);
        a.pickup = 1;
        self.launch(g, a);
        Some(event)
    }

    /// `EquipmentDispenseItemBehavior`; `throws` when the item is spat out if nobody wears it.
    fn dispense_equipment(&self, g: &mut TenantInner, src: &Source, s: &ItemStack, throws: bool) -> Done {
        let b = block_box(src.front);
        let inv = super::traits::armor_slot(s);
        if let Some(i) = inv {
            let wearer = g
                .players
                .values()
                .find(|p| {
                    p.dimension == src.dim
                        && p.gamemode != 3
                        && !p.vitals.is_dead
                        && p.inventory.slots[i].is_empty()
                        && super::player_move::bb(p).intersects(&b)
                })
                .map(|p| p.entity_id);
            if let Some(eid) = wearer {
                self.set_inv_slot(g, eid, i, one(s));
                return (shrunk(s, 1), 1000);
            }
            // Main hand, off hand, feet, legs, chest, head
            let k = [5, 4, 3, 2, 1][[5, 6, 7, 8, 45].iter().position(|v| *v == i).unwrap_or(0)];
            let stand = g.mobs.iter_mut().find(|m| {
                m.dimension == src.dim
                    && m.def().name == "armor_stand"
                    && m.worn(k).is_empty()
                    && mob_box(m).intersects(&b)
            });
            if let Some(m) = stand {
                m.wear(k, one(s));
                let id = m.entity_id;
                self.equip_sound(g, id, k, s);
                return (shrunk(s, 1), 1000);
            }
        }
        if throws {
            (self.throw_one(g, src, s), 1000)
        } else {
            (*s, 1001)
        }
    }

    /// `BaseFireBlock.canBePlacedAt`
    fn fire_fits(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, dir: Dir) -> bool {
        let w = g.world_for_mut(dim);
        if !blocks::is_air(w.get_block(pos)) {
            return false;
        }
        let fire = behavior::fire_state(w, pos);
        behavior::can_survive(w, pos, fire) || behavior::portal_fits(w, pos, dir)
    }

    /// `BucketItem.emptyContents` without a player, `SolidBucketItem` for powder snow.
    fn empty_bucket(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, bucket: &str) -> bool {
        let interner = self.interner.clone();
        let st = g.world_for_mut(dim).get_block(pos);
        if bucket == "powder_snow_bucket" {
            if !blocks::is_air(st) {
                return false;
            }
            self.set_state(g, dim, &interner, pos, default_state("powder_snow"), 3);
            self.sound_at(g, dim, pos, "item.bucket.empty_powder_snow");
            g.block_event(dim, Event::FluidPlace, pos, -1);
            return true;
        }
        let water = bucket != "lava_bucket";
        let kind = if water { fluids::WATER } else { fluids::LAVA };
        let gives_way = atomic_data::state_bits::replaceable(st) || !atomic_data::state_bits::legacy_solid(st);
        let gives_way = gives_way && !matches!(atomic_data::block_class(st), C::EndPortalBlock | C::EndGatewayBlock);
        let container = fluids::is_container(st);
        if !(blocks::is_air(st) || gives_way || container && fluids::container_can_place(st, kind, true)) {
            return false;
        }
        if dim == Dimension::TheNether && water {
            let pitch = 2.6 + (g.world_for_mut(dim).rand_f32() - g.world_for_mut(dim).rand_f32()) * 0.8;
            g.play_sound(dim, centre(pos), "block.fire.extinguish", 4, 0.5, pitch, None, self.compression());
            return true;
        }
        if container && water {
            self.world_act(g, dim, &interner, |w, cx| {
                fluids::container_place(w, cx, pos, st, Fluid { kind: fluids::WATER, amount: 8, source: true, falling: false })
            });
        } else {
            let liquid = if water { blocks::WATER } else { blocks::LAVA };
            let placed = self.world_act(g, dim, &interner, |w, cx| {
                if gives_way && atomic_data::block_class(st) != C::LiquidBlock && !blocks::is_air(st) {
                    eng::destroy_block(w, cx, pos, true, LIMIT);
                }
                eng::set_block(w, cx, pos, liquid, 11, LIMIT)
            });
            if !placed && !Fluid::of(st).source {
                return false;
            }
        }
        let sound = match bucket {
            "lava_bucket" => "item.bucket.empty_lava",
            "water_bucket" => "item.bucket.empty",
            "axolotl_bucket" => "item.bucket.empty_axolotl",
            "tadpole_bucket" => "item.bucket.empty_tadpole",
            _ => "item.bucket.empty_fish",
        };
        // MobBucketItem sounds are neutral, those of fluids belong to blocks.
        let source = if matches!(bucket, "water_bucket" | "lava_bucket") { 4 } else { 6 };
        g.play_sound(dim, centre(pos), sound, source, 1.0, 1.0, None, self.compression());
        g.block_event(dim, Event::FluidPlace, pos, -1);
        true
    }

    /// `BucketPickup.pickupBlock`
    fn fill_bucket(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16) -> Option<&'static str> {
        let interner = self.interner.clone();
        if name_of(st) == "powder_snow" {
            self.set_state(g, dim, &interner, pos, blocks::AIR, 11);
            g.level_event(dim, 2001, pos, st as i32, false, self.compression());
            return Some("powder_snow_bucket");
        }
        let f = Fluid::of(st);
        if atomic_data::block_class(st) == C::LiquidBlock {
            if !f.source {
                return None;
            }
            self.set_state(g, dim, &interner, pos, blocks::AIR, 11);
            return Some(if f.kind == fluids::WATER { "water_bucket" } else { "lava_bucket" });
        }
        if prop(st, "waterlogged") == Some("true") {
            self.world_act(g, dim, &interner, |w, cx| {
                eng::set_block(w, cx, pos, with(st, "waterlogged", "false"), 3, LIMIT);
                if !behavior::can_survive(w, pos, with(st, "waterlogged", "false")) {
                    eng::destroy_block(w, cx, pos, true, LIMIT);
                }
            });
            return Some("water_bucket");
        }
        None
    }

    /// `EntityType.spawn`: an entity from an egg or bucket, which introduces itself.
    pub(crate) fn spawn_from_item(&self, g: &mut TenantInner, dim: Dimension, kind: &str, at: (f64, f64, f64), nbt: &Compound) -> Option<i32> {
        let n = g.mobs.len();
        self.summon_entity(g, dim, kind, at, nbt)?;
        let i = n.min(g.mobs.len());
        let m = g.mobs.get_mut(i)?;
        if nbt.get("Rotation").is_none() {
            m.yaw = (m.uuid.as_u128() as u32 % 360) as f32 - 180.0;
        }
        self.mob_sound(g, &g.mobs[i], crate::mob::sounds::Kind::Ambient);
        Some(g.mobs[i].entity_id)
    }

    // -----------------------------------------------------------------------------------------
    // Golems and withers
    // -----------------------------------------------------------------------------------------

    /// `CarvedPumpkinBlock.trySpawnGolem`
    pub(crate) fn build_golem(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let w = g.world_for_mut(dim);
        let snow = find(w, pos, &["^", "#", "#"], &snow_part);
        let (m, kind) = match snow {
            Some(m) => (m, "snow_golem"),
            None => match find(w, pos, &["~^~", "###", "~#~"], &iron_part) {
                Some(m) => (m, "iron_golem"),
                None => return,
            },
        };
        let at = m.at((kind == "iron_golem") as i32, 2);
        let Some(id) = self.spawn_mob_at(g, kind, dim, [at.x as f64 + 0.5, at.y as f64 + 0.05, at.z as f64 + 0.5], 0.0) else { return };
        if let Some(e) = g.mobs.iter_mut().find(|e| e.entity_id == id) {
            e.player_created = kind == "iron_golem";
        }
        self.clear_pattern(g, dim, &m, kind == "iron_golem");
        self.told_of_summoning(g, id);
    }

    /// `SUMMONED_ENTITY` for the players around.
    pub(crate) fn told_of_summoning(&self, g: &mut TenantInner, id: i32) {
        let Some(e) = g.subject(id) else { return };
        let reach = if e.kind == "wither" { 50.0 } else { 5.0 } + 0.5;
        self.criterion_near(g, e.dim, e.pos, [reach; 3], "summoned_entity", &|g, w, me| super::advancements::about(g, &w["entity"], &e, me.pos));
    }

    /// `WitherSkullBlock.checkSpawn`
    pub(crate) fn build_wither(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        if g.settings.difficulty == 0 {
            return;
        }
        let Some(m) = find(g.world_for_mut(dim), pos, &["^^^", "###", "~#~"], &wither_part) else { return };
        let at = m.at(1, 2);
        let yaw = if m.forwards.axis() == 0 { 0.0 } else { 90.0 };
        let mut nbt = Compound::new();
        nbt.put("Rotation", Tag::List(vec![Tag::Float(yaw), Tag::Float(0.0)]));
        nbt.put("Invul", Tag::Int(220));
        let max = 300.0f32;
        nbt.put("Health", Tag::Float(max / 3.0));
        self.summon_entity(g, dim, "wither", (at.x as f64 + 0.5, at.y as f64 + 0.55, at.z as f64 + 0.5), &nbt);
        self.clear_pattern(g, dim, &m, true);
    }

    fn clear_pattern(&self, g: &mut TenantInner, dim: Dimension, m: &Match, wide: bool) {
        let interner = self.interner.clone();
        let all: Vec<BlockPos> = (0..if wide { 3 } else { 1 }).flat_map(|x| (0..3).map(move |y| (x, y))).map(|(x, y)| m.at(x, y)).collect();
        for p in &all {
            let st = g.world_for_mut(dim).get_block(*p);
            self.set_state(g, dim, &interner, *p, blocks::AIR, 2);
            g.block_entities.remove(&(dim, *p));
            g.block_entity_extra.remove(&(dim, *p));
            g.level_event(dim, 2001, *p, st as i32, false, self.compression());
        }
        self.world_act(g, dim, &interner, |w, cx| {
            for p in &all {
                eng::update_neighbors_at(w, cx, *p, 0);
            }
        });
    }
}

fn centre(p: BlockPos) -> (f64, f64, f64) {
    (p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5)
}

fn block_box(p: BlockPos) -> Aabb {
    let at = [p.x as f64, p.y as f64, p.z as f64];
    Aabb { min: at, max: at.map(|v| v + 1.0) }
}

pub(crate) fn mob_box(m: &crate::mob_ai::WorldMob) -> Aabb {
    let (w, h, _) = crate::mob::dims(m);
    Aabb::of_entity(m.x, m.y, m.z, w, h)
}

/// `EntityType.getYOffset`: rest on what is in the block, below the middle of the one above.
fn spawn_height(w: &TenantWorld, p: BlockPos) -> f64 {
    let b = Aabb { min: [p.x as f64, p.y as f64, p.z as f64], max: [p.x as f64 + 1.0, p.y as f64 + 1.0, p.z as f64 + 1.0] };
    let top = physics::block_collisions(w, &b).iter().map(|b| b.max[1]).fold(p.y as f64, f64::max);
    (top - p.y as f64).min(1.0)
}

/// `BlockPattern.BlockPatternMatch`: the front top left corner and its axes.
struct Match {
    origin: BlockPos,
    forwards: Dir,
    up: Dir,
}

impl Match {
    /// `translateAndRotate` at depth 0
    fn at(&self, palm: i32, thumb: i32) -> BlockPos {
        let (f, u) = (self.forwards.offset(), self.up.offset());
        // forwards x up
        let c = (f.1 * u.2 - f.2 * u.1, f.2 * u.0 - f.0 * u.2, f.0 * u.1 - f.1 * u.0);
        let o = self.origin;
        BlockPos::new(o.x - u.0 * thumb + c.0 * palm, o.y - u.1 * thumb + c.1 * palm, o.z - u.2 * thumb + c.2 * palm)
    }
}

fn snow_part(c: u8, st: u16) -> bool {
    match c {
        b'^' => matches!(name_of(st), "carved_pumpkin" | "jack_o_lantern"),
        _ => name_of(st) == "snow_block",
    }
}

fn iron_part(c: u8, st: u16) -> bool {
    match c {
        b'^' => matches!(name_of(st), "carved_pumpkin" | "jack_o_lantern"),
        b'~' => blocks::is_air(st),
        _ => name_of(st) == "iron_block",
    }
}

fn wither_part(c: u8, st: u16) -> bool {
    match c {
        b'^' => matches!(name_of(st), "wither_skeleton_skull" | "wither_skeleton_wall_skull"),
        b'~' => blocks::is_air(st),
        _ => tagged(st, "wither_summon_base_blocks"),
    }
}

/// `BlockPattern.find`
fn find(w: &TenantWorld, pos: BlockPos, rows: &[&str], part: &dyn Fn(u8, u16) -> bool) -> Option<Match> {
    // Quick way out: something of the pattern has to be next to the block.
    let near = Dir::ALL.iter().any(|d| part(b'#', w.get_block(rel(pos, *d))));
    if !near {
        return None;
    }
    let max = rows.len() as i32;
    for z in 0..max {
        for y in 0..max {
            for x in 0..max {
                let origin = BlockPos::new(pos.x + x, pos.y + y, pos.z + z);
                for forwards in Dir::ALL {
                    for up in Dir::ALL {
                        if up == forwards || up == forwards.opposite() {
                            continue;
                        }
                        let m = Match { origin, forwards, up };
                        let fits = rows.iter().enumerate().all(|(r, row)| {
                            row.bytes().enumerate().all(|(k, c)| c == b' ' || part(c, w.get_block(m.at(k as i32, r as i32))))
                        });
                        if fits {
                            return Some(m);
                        }
                    }
                }
            }
        }
    }
    None
}
