//! `LivingEntity` ticking: fluids, air, input, jumping, travel, collisions, block effects,
//! pushing and movement packets.

use crate::vanilla::contact;
use crate::vanilla::player_hurt::Blame;
use super::control::MoveKind;
use super::special::Special;
use super::turning::Takes;
use super::{cos, sin, Cx, Ent, RAD};
use crate::combat::effect_id;
use crate::mob_ai::{MobExtra, WorldMob};
use crate::vanilla::armor_stand;
use crate::vanilla::nbt::Tag;
use crate::vanilla::attributes::attr;
use crate::vanilla::entity_tick::{lava_push, WATER_PUSH};
use crate::vanilla::living::damage_id;
use atomic_data::{is_instance, state_bits, BlockClass as C};
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::physics::{block_collisions, block_collisions_for, collide_with_step, collision_boxes_for, fluid_push, Aabb, Stance};
use atomic_world::vredstone::tagged;

fn name_of(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn prop(st: u16, name: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, name)
}

pub fn max_health(m: &WorldMob) -> f32 {
    match m.extra {
        MobExtra::Slime { size } => (size as f32 * size as f32).max(1.0),
        _ => super::attribute(m, attr::MAX_HEALTH) as f32,
    }
}

/// `ActivationRange.checkEntityImmunities`: ticks a mob outside the activation range stays awake.
pub fn immunity(m: &WorldMob, slept: u64) -> u64 {
    let Some(a) = &m.ai else { return 1 };
    if m.fire_ticks > 0 {
        return 2;
    }
    if a.in_water && m.def().category as u8 != 3 || !a.on_ground || m.vx * m.vx + m.vz * m.vz > 9.999_999_747_378_752e-6 {
        return 100;
    }
    if a.jumping || m.invulnerable_ticks > 10 || m.ext.as_ref().is_some_and(|e| !e.effects.list.is_empty()) {
        return 1;
    }
    if a.target.is_some() {
        return 20;
    }
    if m.def().name == "villager" {
        use super::brain::Activity;
        match m.keep.as_ref().and_then(|k| k.brain.as_ref()).map(|b| b.active) {
            Some(Activity::Hide | Activity::Panic) => return 100,
            Some(Activity::Work) if slept >= 100 => return 20,
            _ => {}
        }
    }
    if m.is_baby || m.love_ticks > 0 {
        return 5;
    }
    1
}

fn has_tag(m: &WorldMob, tag: &str) -> bool {
    atomic_data::entity_tag_id_by_name(tag).is_some_and(|t| atomic_data::entity_has_tag(t, m.entity_type_id))
}

pub(super) fn water_animal(name: &str) -> bool {
    matches!(name, "cod" | "salmon" | "pufferfish" | "tropical_fish" | "tadpole" | "squid" | "glow_squid")
}

/// Mobs that ignore falls (`checkFallDamage` is empty).
fn never_falls(name: &str) -> bool {
    matches!(name, "bat" | "allay" | "bee" | "parrot" | "ghast" | "happy_ghast" | "phantom" | "vex")
}

pub fn tick(c: &mut Cx, no_ai: bool) {
    if !super::creaking::lives(c) || !no_ai && super::turning::tick(c) {
        return;
    }
    let p = c.pos();
    let a = c.aim();
    a.tick_count += 1;
    let cell = |p: [f64; 3]| p.map(|v| v.floor() as i32);
    let moved = a.tick_count == 1 || cell(a.old) != cell(p);
    a.old = p;
    if a.swing > 0 {
        a.swing -= 1;
    }
    if matches!(c.ai().special, Special::Steered(_)) {
        super::steered::begin(c, no_ai);
    }
    if super::ghasts::state(c.m()).is_some_and(|h| h.baby != c.m().is_baby) {
        // ageBoundaryReached
        let new = super::kinds::create_ai(c.m(), c.now);
        let a = c.aim();
        (a.goals, a.targets, a.nav, a.mv, a.look, a.special) = (new.goals, new.targets, new.nav, new.mv, new.look, new.special);
    }
    if c.ai().tick_count == 1 && super::angry::is_neutral(c.name()) {
        super::angry::begin(c);
    }
    if !base_tick(c) {
        return;
    }
    if c.m().equipment.is_some() || c.ai().soul > 0 {
        let i = c.i;
        c.rt.mob_walks(c.g, i, moved);
    }
    let stand = armor_stand::is_stand(c.m());
    make_room(c);
    timers(c);
    if !c.sync() {
        return;
    }
    if !stand && c.g.features().combat {
        super::life::sun_burn(c);
    }
    if !no_ai && c.name() == "fox" {
        super::foxes::before(c);
    }
    if !ai_step(c, no_ai || stand, stand) {
        return;
    }
    match c.name() {
        "ravager" => super::ravager::tick(c),
        "camel" if c.m().keep.is_some() => super::beasts::camel_dashes(c),
        "iron_golem" | "polar_bear" | "wolf" => super::angry::update(c, true),
        _ => {}
    }
    if stand {
        let yaw = c.m().yaw;
        let a = c.aim();
        (a.head_yaw, a.body_yaw) = (yaw, yaw);
    } else if no_ai && matches!(c.name(), "creeper" | "slime" | "magma_cube") {
        // Fuses burn without a mind, and slimes notice the ground.
        if !super::special::after_tick(c) {
            return;
        }
    } else if !no_ai {
        // Rolled up or sitting, it does not turn.
        if super::beasts::keeps_still(c) {
            let max = super::control::max_head_yaw(c.name());
            let a = c.aim();
            a.head_yaw = super::rotate_if_necessary(a.head_yaw, a.body_yaw, max);
        } else if !super::creaking::frozen(c.m()) {
            c.tick_body();
        }
        if !super::special::after_tick(c) {
            return;
        }
    }
    if !no_ai && c.name() == "wither" {
        // ServerBossEvent.setProgress
        let left = (c.m().health / super::attribute(c.m(), attr::MAX_HEALTH) as f32).clamp(0.0, 1.0);
        if left != c.ai().bar {
            c.aim().bar = left;
            let pkt = atomic_protocol::packets::encode_boss_event_health(c.m().uuid, left, c.rt.compression());
            for p in c.g.players.values().filter(|p| p.bars.iter().any(|b| b.0 == c.id)) {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
    }
    if super::beasts::is_beast(c.name()) {
        super::beasts::tick(c, no_ai);
    }
    match c.name() {
        "fox" if !no_ai => super::foxes::after(c),
        "happy_ghast" => super::ghasts::tick(c),
        "strider" => super::steered::after(c),
        "panda" => super::pandas::tick(c),
        _ => {}
    }
    if !super::habits::tick(c, no_ai) {
        return;
    }
    c.aim().unsent = true;
}

/// `LivingEntity.baseTick`; false when the mob died.
fn base_tick(c: &mut Cx) -> bool {
    let first = c.ai().tick_count == 1;
    let a = c.aim();
    a.was_in_powder_snow = a.in_powder_snow;
    a.in_powder_snow = false;
    update_fluids(c);
    let eye = [c.m().x, c.eye_y(), c.m().z];
    let eb = BlockPos::new(eye[0].floor() as i32, eye[1].floor() as i32, eye[2].floor() as i32);
    let est = c.state(eb);
    let in_water = state_bits::fluid_kind(est) == 1 && {
        let above = state_bits::fluid_kind(c.state(BlockPos::new(eb.x, eb.y + 1, eb.z))) == 1;
        let h = if above { 1.0 } else { state_bits::fluid_amount(est) as f64 / 9.0 };
        eb.y as f64 + h > eye[1]
    };
    if !super::life::burn(c) {
        return false;
    }
    let a = c.aim();
    a.eye_in_water = in_water;
    if a.in_lava {
        a.fall_distance *= 0.5;
    }
    super::sounds::ambient(c);
    let name = c.name();
    // The bed is gone.
    if c.m().sleeping().is_some_and(|p| !super::brain::is_bed(c.state(p))) {
        c.rt.mob_wakes(c.g, c.i);
    }
    if !first && c.g.features().combat && c.m().sleeping().is_none() && in_wall(c) && !c.hurt_me(1.0, "in_wall") {
        return false;
    }
    // Air
    let bubble = blocks::is_bubble_column(est);
    let breathes = has_tag(c.m(), "can_breathe_under_water")
        || matches!(name, "iron_golem" | "happy_ghast")
        || c.m().ext.as_ref().is_some_and(|e| e.effects.has(effect_id::WATER_BREATHING));
    let water_animal = water_animal(name);
    let drowns = if water_animal { !c.ai().in_water } else { in_water && !bubble && !breathes };
    let held = drowns && {
        let bonus = crate::vanilla::attributes::attr_id("oxygen_bonus").map_or(0.0, |a| c.attr(a));
        bonus > 0.0 && crate::vanilla::enchants::holds_breath(bonus, c.rng().f64())
    };
    let a = c.aim();
    if drowns {
        a.air -= !held as i16;
        if a.air == -20 {
            a.air = 0;
            if !water_animal {
                c.event(67);
            }
            if !c.hurt_me(2.0, "drown") {
                return false;
            }
        }
    } else if water_animal {
        a.air = 300;
    } else if a.air < super::kinds::max_air(name) {
        a.air = if name == "dolphin" { 4800 } else { (a.air + 4).min(super::kinds::max_air(name)) };
    }
    // lastHurtByMob is forgotten after 100 ticks or with the attacker's death.
    if let Some((id, t)) = c.m().last_hurt_by {
        if c.now.saturating_sub(t) > 100 || !c.ent(id).is_some_and(|e| e.alive) {
            c.mm().last_hurt_by = None;
        }
    }
    let m = c.mm();
    if m.age != 0 && name != "tadpole" {
        m.age -= m.age.signum();
        let grew = m.is_baby && m.age == 0;
        m.is_baby = m.age < 0;
        m.love_ticks = 0;
        if grew {
            super::beasts::came_of_age(m);
        }
    }
    if m.love_ticks > 0 {
        m.love_ticks -= 1;
    }
    true
}

fn in_wall(c: &Cx) -> bool {
    let (w, _, _) = c.dims();
    let half = w as f32 as f64 * 0.8 / 2.0;
    let (x, y, z) = (c.m().x, c.eye_y(), c.m().z);
    let b = Aabb { min: [x - half, y - 5.0e-7, z - half], max: [x + half, y + 5.0e-7, z + half] };
    for bx in b.min[0].floor() as i32..=b.max[0].floor() as i32 {
        for by in b.min[1].floor() as i32..=b.max[1].floor() as i32 {
            for bz in b.min[2].floor() as i32..=b.max[2].floor() as i32 {
                let st = c.state(BlockPos::new(bx, by, bz));
                if state_bits::suffocating(st)
                    && atomic_data::collision_boxes(st).iter().any(|s| {
                        Aabb {
                            min: [bx as f64 + s[0], by as f64 + s[1], bz as f64 + s[2]],
                            max: [bx as f64 + s[3], by as f64 + s[4], bz as f64 + s[5]],
                        }
                        .intersects(&b)
                    })
                {
                    return true;
                }
            }
        }
    }
    false
}

/// `updateInWaterStateAndDoFluidPushing`
fn update_fluids(c: &mut Cx) {
    let bb = c.bb();
    let name = c.name();
    let pushed = !(water_animal(name)
        || matches!(name, "axolotl" | "frog" | "turtle")
        || matches!(c.ai().special, Special::Drowned { .. }) && c.ai().eye_in_water);
    let mut v = c.vel();
    let w = fluid_push(c.w(), &bb, &mut v, true, WATER_PUSH, pushed, false);
    let l = fluid_push(c.w(), &bb, &mut v, false, lava_push(c.dim), pushed, false);
    c.set_vel(v);
    let first = c.ai().tick_count <= 1;
    if w.touching && !c.ai().in_water && !first {
        let sound = match name {
            "axolotl" => "entity.axolotl.splash",
            "dolphin" => "entity.dolphin.splash",
            _ if c.m().is_hostile() && !matches!(name, "slime" | "magma_cube" | "ghast" | "phantom" | "shulker" | "ender_dragon") => "entity.hostile.splash",
            _ => "entity.generic.splash",
        };
        let p = c.pos();
        if c.m().ext.as_ref().is_none_or(|e| !e.silent) {
            let source = if c.m().is_hostile() { 5 } else { 6 };
            c.rt.splash(c.g, c.dim, p, v, c.id, sound, source);
        }
    }
    let a = c.aim();
    a.in_water = w.touching;
    a.water_h = w.height;
    a.lava_h = l.height;
    a.in_lava = l.height > 0.0 && a.tick_count > 1;
    if w.touching {
        a.fall_distance = 0.0;
    }
}

/// `LivingEntity.aiStep`
/// `fudgePositionAfterSizeChange`: something that grew stays around its middle if there is room.
fn make_room(c: &mut Cx) {
    let (w, h, _) = c.dims();
    let [ow, oh] = std::mem::replace(&mut c.aim().size, [w, h]);
    if (w > ow || h > oh) && !armor_stand::is_stand(c.m()) && w <= 4.0 && h <= 4.0 {
        let p = c.pos();
        let y = p[1] + oh / 2.0 - h / 2.0;
        let b = Aabb::of_entity(p[0], y, p[2], w, h);
        if !block_collisions_for(c.w(), &b, Stance::at(y)).iter().any(|o| o.intersects(&b)) {
            c.mm().y = y;
        }
    }
}

/// Clocks that run without a mind, too.
fn timers(c: &mut Cx) {
    let name = c.name();
    match name {
        "enderman" => super::angry::update(c, true),
        "chicken" if c.m().no_ai() && !c.m().is_baby => c.mm().egg_time -= 1,
        "endermite" => {
            c.mm().keep_mut().life += 1;
        }
        "vex" if c.m().no_ai() => {
            if let Special::Vex { life, .. } = &mut c.aim().special {
                *life = (*life - 1).max(0);
            }
        }
        "tadpole" => {
            // It only gets older, until it is a frog.
            c.mm().age += 1;
            if c.m().age >= 24000 {
                let (i, id) = (c.i, c.id);
                let at = c.pos();
                if let Some(f) = c.rt.convert_mob(c.g, i, "frog", Takes::NOTHING) {
                    let b = c.g.birth_at(c.dim, at, super::birth::Reason::Event);
                    let mut r = super::Rng(f as u64 ^ c.now << 20);
                    if let Some(m) = c.g.mobs.iter_mut().find(|m| m.entity_id == f) {
                        super::birth::be_born(m, &b, &mut Default::default(), &mut r);
                        m.age = 0;
                        m.is_baby = false;
                        m.ext_mut().persistence_required = true;
                    }
                    let _ = id;
                    c.g.play_sound(c.dim, (at[0], at[1], at[2]), "entity.tadpole.grow_up", 6, 0.15, 1.0, None, c.rt.compression());
                }
                return;
            }
        }
        "trader_llama" if !c.m().tame() && c.m().rider.is_none() => {
            // maybeDespawn: it leaves with its trader, or on its own clock.
            let holder = c.g.holder_of(c.id);
            let trader = holder.and_then(|h| c.g.mobs.iter().find(|m| m.entity_id == h && m.def().name == "wandering_trader"));
            let other = holder.is_some() && trader.is_none();
            let theirs = trader.and_then(|t| t.keep.as_ref()).map(|k| k.life - 1);
            if !other {
                let k = c.mm().keep_mut();
                k.life = theirs.unwrap_or(k.life - 1);
                if k.life <= 0 {
                    let (i, id) = (c.i, c.id);
                    c.rt.unleash(c.g, id, false);
                    c.g.mobs.remove(i);
                    return;
                }
            }
        }
        _ => {}
    }
    let Some(n) = c.mm().keep.as_mut().and_then(|k| k.nbt.as_mut()) else { return };
    let mut count = |k: &str, by: i64, floor: i64| {
        let Some(t) = n.get_mut(k) else { return };
        let v = t.as_f64().unwrap_or(0.0) as i64 + by;
        let v = v.max(floor);
        *t = match t {
            Tag::Long(_) => Tag::Long(v),
            _ => Tag::Int(v as i32),
        };
    };
    match name {
        "allay" => count("DuplicationCooldown", -1, 0),
        "skeleton_horse" => count("SkeletonTrapTime", 1, 0),
        _ => {}
    }
}

fn ai_step(c: &mut Cx, no_ai: bool, stand: bool) -> bool {
    if c.name() == "creaking" {
        super::creaking::step(c);
    }
    // ArmorStand.hasPhysics
    let falls = stand && armor_stand::stand(c.m()).is_some_and(|s| !s.marker()) && !c.m().ext.as_ref().is_some_and(|e| e.no_gravity);
    let a = c.aim();
    a.no_jump_delay = a.no_jump_delay.saturating_sub(1);
    let m = c.mm();
    for v in [&mut m.vx, &mut m.vy, &mut m.vz] {
        if v.abs() < 0.003 {
            *v = 0.0;
        }
    }
    let a = c.aim();
    a.xxa *= 0.98;
    a.zza *= 0.98;
    a.darts.tick();
    if no_ai || c.name() == "ravager" && super::ravager::stands_still(c) {
        let a = c.aim();
        (a.jumping, a.xxa, a.zza) = (false, 0.0, 0.0);
    } else {
        server_ai_step(c);
    }
    if !c.sync() {
        return false;
    }
    // Jumping
    if c.ai().jumping {
        let threshold = jump_threshold(c);
        let a = c.ai();
        let h = if a.in_lava { a.lava_h } else { a.water_h };
        let water = a.in_water && h > 0.0;
        if water && !(a.on_ground && h <= threshold) {
            jump_in_liquid(c);
        } else if a.in_lava && !(a.on_ground && h <= threshold) {
            jump_in_liquid(c);
        } else if (a.on_ground || water && h <= threshold) && a.no_jump_delay == 0 {
            jump_from_ground(c);
            c.aim().no_jump_delay = 10;
        }
    } else {
        c.aim().no_jump_delay = 0;
    }
    let slow = c.m().ext.as_ref().is_some_and(|e| e.effects.has(effect_id::SLOW_FALLING) || e.effects.has(effect_id::LEVITATION));
    if slow {
        c.aim().fall_distance = 0.0;
    }
    // A player at the reins: the client moves it and tells.
    let driven = c.m().rider.is_some() && c.g.driver(c.id).is_some();
    if driven {
        c.set_vel([0.0; 3]);
    }
    if c.name() == "shulker" {
        super::shulkers::tick(c);
        if !block_effects(c) {
            return false;
        }
    } else if (!no_ai || falls) && !driven && !travel(c) || !block_effects(c) {
        return false;
    }
    // Freezing
    let a = c.aim();
    if !a.in_powder_snow {
        a.frozen_ticks = (a.frozen_ticks - 2).max(0);
    }
    if a.tick_count % 40 == 0 && a.frozen_ticks >= 140 {
        if !c.hurt_me(1.0, "freeze") {
            return false;
        }
    }
    if !stand {
        push_entities(c);
    }
    if !c.sync() {
        return false;
    }
    super::life::pick_up(c);
    // Water hurts blazes, endermen, striders and snow golems.
    if matches!(c.name(), "blaze" | "enderman" | "strider" | "snow_golem") && (c.ai().in_water || c.in_rain()) {
        return c.hurt_me(1.0, "drown");
    }
    true
}

/// `Mob.serverAiStep`
fn server_ai_step(c: &mut Cx) {
    let a = c.aim();
    a.seen.clear();
    let full = a.tick_count <= 1 || (a.tick_count as i64 + c.id as i64) % 2 == 0;
    let hostile = matches!(c.m().def().category, atomic_data::MobCategory::Monster);
    // Raiders tire of standing about three times as fast.
    c.mm().no_action += if super::raids::is_raider(c.name()) { 3 } else { 1 };
    if hostile && c.ai().tick_count % 4 == 0 {
        let p = c.pos();
        let eye = BlockPos::new(p[0].floor() as i32, c.eye_y().floor() as i32, p[2].floor() as i32);
        if c.light_cost(eye) > 0.0 {
            c.mm().no_action += 8;
        }
    }
    if c.name() == "wandering_trader" {
        super::wanderers::step(c);
    }
    if c.g.features().combat {
        c.tick_selector(true, full);
        if !c.sync() {
            return;
        }
    } else {
        // Nobody to fight, so nobody to look for.
        c.set_target(None);
    }
    c.tick_selector(false, full);
    if !c.sync() {
        return;
    }
    if let Some((to, speed)) = c.aim().follow.take() {
        c.go_to(to, speed);
    }
    // Bees at a flower do not go anywhere.
    let still = super::creaking::frozen(c.m());
    if !still && !matches!(c.ai().special, super::special::Special::Bee(b) if b.pollinating) {
        c.tick_nav();
    }
    super::special::server_step(c);
    if !c.sync() {
        return;
    }
    if super::creaking::frozen(c.m()) {
        let a = c.aim();
        a.jumping = false;
        return;
    }
    // FoxMoveControl, PandaMoveControl, FoxLookControl
    let stays = match c.name() {
        "fox" => super::foxes::stays(c),
        "panda" => !super::pandas::free(c),
        _ => false,
    };
    if !stays {
        c.tick_move();
    }
    if !super::foxes::is(c, super::foxes::SLEEPS) {
        c.tick_look();
    }
    // JumpControl.tick
    let a = c.aim();
    if !matches!(a.special, Special::Rabbit { .. }) {
        a.jumping = std::mem::take(&mut a.jump);
    } else if a.jump {
        super::special::rabbit_start_jump(c);
    }
}

fn jump_in_liquid(c: &mut Cx) {
    let a = c.ai();
    let magma = c.name() == "magma_cube" && a.in_lava;
    // Mob.jumpInLiquid: mobs that cannot float in water jump harder
    let up = if magma {
        let size = if let MobExtra::Slime { size } = c.m().extra { size as f64 } else { 1.0 };
        c.mm().vy = 0.22 + size * 0.05;
        return;
    } else if a.nav.can_float || a.in_lava && c.name() == "bee" {
        0.04f32 as f64
    } else if c.name() == "bee" {
        0.01
    } else {
        0.3
    };
    c.mm().vy += up;
}

/// `getJumpPower(multiplier)`
fn jump_power(c: &Cx, mult: f32) -> f32 {
    let factor = |p: BlockPos| if name_of(c.state(p)) == "honey_block" { 0.5 } else { 1.0 };
    let f = factor(c.block());
    let f = if f == 1.0 { factor(affecting_block(c)) } else { f };
    let boost = c.m().ext.as_ref().map_or(0, |e| e.effects.level(effect_id::JUMP_BOOST));
    c.attr(attr::JUMP_STRENGTH) as f32 * mult * f + 0.1 * boost as f32
}

pub fn jump_from_ground(c: &mut Cx) {
    let mut mult = 1.0;
    let rabbit = matches!(c.ai().special, Special::Rabbit { .. });
    if rabbit {
        let a = c.ai();
        let mut f = if a.mv.speed <= 0.6 { 0.2 } else { 0.3 };
        let y = c.m().y;
        if a.nav.path.as_ref().is_some_and(|p| !p.done() && p.nodes[p.next].y as f64 > y + 0.5) {
            f = 0.5;
        }
        if a.h_collision || a.jumping && a.mv.y > y + 0.5 {
            f = 0.5;
        }
        mult = f / 0.42f32;
    }
    let pow = jump_power(c, mult);
    if pow <= 1.0e-5 {
        return;
    }
    c.aim().impulse = true;
    let slime = matches!(c.m().extra, MobExtra::Slime { .. });
    let magma = c.name() == "magma_cube";
    let size = if let MobExtra::Slime { size } = c.m().extra { size as f32 } else { 0.0 };
    let m = c.mm();
    m.vy = if magma { (pow + size * 0.1) as f64 } else if slime { pow as f64 } else { m.vy.max(pow as f64) };
    if rabbit {
        if c.ai().mv.speed > 0.0 {
            let v = c.vel();
            if v[0] * v[0] + v[2] * v[2] < 0.01 {
                move_relative(c, 0.1, [0.0, 0.0, 1.0]);
            }
        }
        c.event(1);
    }
}

/// `getOnPos(offset)`: the supporting block is the one under the centre, or whichever holds the mob.
fn on_pos(c: &Cx, off: f64) -> BlockPos {
    let p = c.pos();
    let y = (p[1] - off).floor() as i32;
    let centre = BlockPos::new(p[0].floor() as i32, y, p[2].floor() as i32);
    if !c.ai().on_ground || !blocks::is_air(c.state(centre)) {
        return centre;
    }
    // findSupportingBlock: the closest colliding block under the feet
    let (w, _, _) = c.dims();
    let h = w / 2.0;
    let feet = Aabb { min: [p[0] - h, p[1] - 1.0e-6, p[2] - h], max: [p[0] + h, p[1], p[2] + h] };
    let mut best: Option<(f64, BlockPos)> = None;
    for x in feet.min[0].floor() as i32..=feet.max[0].floor() as i32 {
        for z in feet.min[2].floor() as i32..=feet.max[2].floor() as i32 {
            let q = BlockPos::new(x, (p[1] - 1.0e-6).floor() as i32, z);
            let hit = collision_boxes_for(c.state(q), q.y, Stance::at(p[1])).iter().any(|s| {
                Aabb {
                    min: [x as f64 + s[0], q.y as f64 + s[1], z as f64 + s[2]],
                    max: [x as f64 + s[3], q.y as f64 + s[4], z as f64 + s[5]],
                }
                .intersects(&feet)
            });
            if hit {
                let d = (x as f64 + 0.5 - p[0]).powi(2) + (q.y as f64 + 0.5 - p[1]).powi(2) + (z as f64 + 0.5 - p[2]).powi(2);
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, q));
                }
            }
        }
    }
    match best {
        Some((_, q)) => {
            let st = c.state(q);
            let tall = tagged(st, "walls") || is_instance(st, C::FenceGateBlock) || off <= 0.5 && tagged(st, "fences");
            if tall || off <= 1.0e-5 { q } else { BlockPos::new(q.x, y, q.z) }
        }
        None => centre,
    }
}

/// `getBlockPosBelowThatAffectsMyMovement`
fn affecting_block(c: &Cx) -> BlockPos {
    on_pos(c, 0.500_001f32 as f64)
}

/// `Entity.moveRelative`
pub fn move_relative(c: &mut Cx, amount: f32, input: [f64; 3]) {
    let d = input[0] * input[0] + input[1] * input[1] + input[2] * input[2];
    if d < 1.0e-7 {
        return;
    }
    let k = if d > 1.0 { amount as f64 / d.sqrt() } else { amount as f64 };
    let v = input.map(|x| x * k);
    let yaw = c.m().yaw * RAD;
    let (s, co) = (sin(yaw) as f64, cos(yaw) as f64);
    let m = c.mm();
    m.vx += v[0] * co - v[2] * s;
    m.vy += v[1];
    m.vz += v[2] * co + v[0] * s;
}

pub fn on_climbable(c: &Cx) -> bool {
    match c.ai().special {
        Special::Spider => return c.ai().h_collision,
        _ if matches!(c.name(), "ghast" | "happy_ghast" | "phantom") => return false,
        _ => {}
    }
    let p = c.block();
    let st = c.state(p);
    if tagged(st, "climbable") {
        return true;
    }
    // trapdoorUsableAsLadder
    is_instance(st, C::TrapDoorBlock) && prop(st, "open") == Some("true") && {
        let below = c.state(BlockPos::new(p.x, p.y - 1, p.z));
        name_of(below) == "ladder" && prop(below, "facing") == prop(st, "facing")
    }
}

/// `Entity.move(SELF, delta)` with step-up and fall handling; false when the fall killed the mob.
pub fn do_move(c: &mut Cx) -> bool {
    let mut mv = c.vel();
    if c.ai().no_physics {
        let m = c.mm();
        m.x += mv[0];
        m.y += mv[1];
        m.z += mv[2];
        return true;
    }
    let stuck = c.ai().stuck;
    if stuck[0] * stuck[0] + stuck[1] * stuck[1] + stuck[2] * stuck[2] > 1.0e-7 {
        mv = [mv[0] * stuck[0], mv[1] * stuck[1], mv[2] * stuck[2]];
        c.aim().stuck = [0.0; 3];
        c.set_vel([0.0; 3]);
    }
    let bb = c.bb();
    let step = c.attr(attr::STEP_HEIGHT);
    let mut v = if mv == [0.0; 3] { mv } else { collide_with_step(c.w(), &bb, mv, c.ai().on_ground, step, false) };
    if v[1] < 0.0 && c.name() == "strider" {
        v[1] = super::steered::floats(c.w(), &bb.moved([v[0], 0.0, v[2]]), v[1]);
    }
    let d = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let full = mv[0] * mv[0] + mv[1] * mv[1] + mv[2] * mv[2];
    if d > 1.0e-7 || full - d < 1.0e-7 {
        let m = c.mm();
        m.x += v[0];
        m.y += v[1];
        m.z += v[2];
    }
    let (hx, hz) = ((mv[0] - v[0]).abs() >= 1.0e-5, (mv[2] - v[2]).abs() >= 1.0e-5);
    let vertical = mv[1] != v[1];
    let a = c.aim();
    a.h_collision = hx || hz;
    if mv[1].abs() > 0.0 {
        a.on_ground = vertical && mv[1] < 0.0;
    }
    let on_ground = a.on_ground;
    let legacy = on_pos(c, 0.2f32 as f64);
    let below = on_pos(c, 1.0e-5f32 as f64);
    let st = c.state(legacy);
    if !never_falls(c.name()) && !fall(c, v[1], on_ground, st) {
        return false;
    }
    let m = c.mm();
    if hx {
        m.vx = 0.0;
    }
    if hz {
        m.vz = 0.0;
    }
    if vertical {
        match name_of(st) {
            "slime_block" if m.vy < 0.0 => m.vy = -m.vy,
            n if n.ends_with("_bed") && m.vy < 0.0 => m.vy = -m.vy * 0.66f32 as f64,
            _ => m.vy = 0.0,
        }
    }
    super::sounds::steps(c, v, legacy, below);
    // getBlockSpeedFactor with MOVEMENT_EFFICIENCY
    let factor = |st: u16| if matches!(name_of(st), "soul_sand" | "honey_block") { 0.4f32 } else { 1.0 };
    let here = c.state(c.block());
    let mut f = factor(here);
    if f == 1.0 && !matches!(name_of(here), "water" | "bubble_column") {
        f = factor(c.state(affecting_block(c)));
    }
    if f != 1.0 {
        let e = c.attr(attr::MOVEMENT_EFFICIENCY) as f32;
        let f = (f + e * (1.0 - f)) as f64;
        let m = c.mm();
        m.vx *= f;
        m.vz *= f;
    }
    true
}

/// Moved by its rider: what is heard of it.
pub fn ridden(c: &mut Cx, d: [f64; 3]) {
    let b = c.bb();
    let down = collide_with_step(c.w(), &b, [0.0, -0.08, 0.0], true, 0.0, false)[1];
    c.aim().on_ground = down > -0.08;
    let (legacy, below) = (on_pos(c, 0.2f32 as f64), on_pos(c, 1.0e-5f32 as f64));
    super::sounds::steps(c, d, legacy, below);
}

/// `Entity.checkFallDamage` and `Block.fallOn`.
fn fall(c: &mut Cx, dy: f64, on_ground: bool, st: u16) -> bool {
    if !c.ai().in_water && dy < 0.0 {
        c.aim().fall_distance -= dy as f32 as f64;
    }
    if !on_ground {
        return true;
    }
    let dist = std::mem::take(&mut c.aim().fall_distance);
    if dist <= 0.0 {
        return true;
    }
    let (id, on) = (c.id, on_pos(c, 0.2f32 as f64));
    c.rt.hit_the_ground(c.g, id, dist, on);
    if name_of(st).ends_with("_bed") {
        return hit_ground(c, dist * 0.5, 1.0);
    }
    let (more, mult, source) = landing(st);
    hit_ground_as(c, dist + more, mult, source)
}

impl crate::tenant::TenantRuntime {
    /// A mob comes down together with what it rides.
    pub(crate) fn mob_fell_with(&self, g: &mut crate::tenant::TenantInner, id: i32, dist: f64, st: u16) {
        let Some(i) = super::index_of(g, id) else { return };
        let (dim, now) = (g.mobs[i].dimension, g.meta.world_age.max(0) as u64);
        let interner = self.interner.clone();
        let mut c = Cx { rt: self, g, interner: &interner, id, i, dim, now };
        let (more, mult, source) = landing(st);
        hit_ground_as(&mut c, dist + more, mult, source);
    }
}

/// `Block.fallOn` apart from beds: how much further it feels, how hard, and the kind of damage.
fn landing(st: u16) -> (f64, f32, &'static str) {
    match name_of(st) {
        "hay_block" | "honey_block" => (0.0, 0.2, "fall"),
        "slime_block" | "powder_snow" => (0.0, 0.0, "fall"),
        "pointed_dripstone" if prop(st, "vertical_direction") == Some("up") && prop(st, "thickness") == Some("tip") => {
            (2.5, 2.0, "stalagmite")
        }
        _ => (0.0, 1.0, "fall"),
    }
}

/// `getFluidJumpThreshold`
pub fn jump_threshold(c: &Cx) -> f64 {
    let eye = c.dims().2;
    if c.name() == "breeze" { eye } else if eye < 0.4 { 0.0 } else { 0.4 }
}

fn hit_ground(c: &mut Cx, dist: f64, mult: f32) -> bool {
    hit_ground_as(c, dist, mult, "fall")
}

fn hit_ground_as(c: &mut Cx, dist: f64, mult: f32, source: &str) -> bool {
    let name = c.name();
    if name == "breeze" && dist > 3.0 {
        c.sound("entity.breeze.land", 1.0, 1.0);
    }
    if has_tag(c.m(), "fall_damage_immune") {
        return true;
    }
    let safe = c.attr(attr::SAFE_FALL_DISTANCE);
    let mut d = (dist + 1.0e-6 - safe) * mult as f64 * c.attr(attr::FALL_DAMAGE_MULTIPLIER);
    match name {
        "goat" => d -= 10.0,
        "frog" => d -= 5.0,
        _ => {}
    }
    let n = d.floor() as i32;
    if n <= 0 {
        return true;
    }
    if name == "creeper" {
        super::special::creeper_fell(c, dist);
    }
    c.sound(if n > 4 { "entity.generic.big_fall" } else { "entity.generic.small_fall" }, 1.0, 1.0);
    c.hurt_me(n as f32, source)
}

fn travel(c: &mut Cx) -> bool {
    let name = c.name();
    let a = c.ai();
    let mut input = [a.xxa as f64, a.yya as f64, a.zza as f64];
    let speed = a.speed;
    let water = a.in_water;
    if a.on_ground && super::beasts::refuses(c) {
        // Camel.travel
        (input[0], input[2]) = (0.0, 0.0);
        let m = c.mm();
        (m.vx, m.vz) = (0.0, 0.0);
    }
    let a = c.ai();
    let idle_sink = |c: &mut Cx| {
        if c.ai().target.is_none() {
            c.mm().vy -= 0.005;
        }
    };
    match name {
        "cod" | "salmon" | "pufferfish" | "tropical_fish" | "tadpole" if water => {
            return glide(c, 0.01, input) && {
                idle_sink(c);
                true
            }
        }
        "dolphin" if water => {
            return glide(c, speed, input) && {
                idle_sink(c);
                true
            }
        }
        "axolotl" | "frog" if water => return glide(c, speed, input),
        "turtle" if water => {
            return glide(c, 0.1, input) && {
                if !matches!(c.ai().special, Special::Turtle { going_home: true, .. }) {
                    idle_sink(c);
                }
                true
            }
        }
        "guardian" | "elder_guardian" if water => {
            return glide(c, 0.1, input) && {
                if c.ai().mv.op != super::control::Op::MoveTo || c.ai().nav.done() {
                    idle_sink(c);
                }
                true
            }
        }
        "drowned" if a.eye_in_water && a.mv.kind == MoveKind::Drowned && super::special::drowned_swims(c) => return glide(c, 0.01, input),
        "squid" | "glow_squid" => return do_move(c),
        "ghast" => return fly(c, 0.02, input),
        "phantom" => return fly_in(c, 0.02, 0.02, 0.2, input),
        "allay" => return fly_in(c, 0.02, 0.02, speed, input),
        "happy_ghast" => {
            let f = c.attr(attr::FLYING_SPEED) as f32 * 5.0 / 3.0;
            return fly_in(c, f, f, f, input);
        }
        _ => {}
    }
    let feet = c.state(c.block());
    let stands = name == "strider" && state_bits::fluid_kind(feet) == 2;
    if (c.ai().in_water || c.ai().in_lava) && !stands {
        travel_fluid(c, input)
    } else {
        travel_air(c, input)
    }
}

/// Swimmers: accelerate, move, lose a tenth of the speed.
fn glide(c: &mut Cx, amount: f32, input: [f64; 3]) -> bool {
    move_relative(c, amount, input);
    if !do_move(c) {
        return false;
    }
    let v = c.vel();
    c.set_vel(v.map(|x| x * 0.9));
    true
}

fn fly(c: &mut Cx, amount: f32, input: [f64; 3]) -> bool {
    fly_in(c, 0.02, 0.02, amount, input)
}

/// `travelFlying`
fn fly_in(c: &mut Cx, water: f32, lava: f32, air: f32, input: [f64; 3]) -> bool {
    let (amount, keep) = if c.ai().in_water {
        (water, 0.8f32 as f64)
    } else if c.ai().in_lava {
        (lava, 0.5)
    } else {
        (air, 0.91f32 as f64)
    };
    move_relative(c, amount, input);
    if !do_move(c) {
        return false;
    }
    let v = c.vel();
    c.set_vel(v.map(|x| x * keep));
    true
}

fn gravity(c: &Cx) -> f64 {
    let m = c.m();
    if m.ext.as_ref().is_some_and(|e| e.no_gravity) {
        return 0.0;
    }
    let g = c.attr(attr::GRAVITY);
    if m.vy <= 0.0 && m.ext.as_ref().is_some_and(|e| e.effects.has(effect_id::SLOW_FALLING)) {
        g.min(0.01)
    } else {
        g
    }
}

fn travel_air(c: &mut Cx, input: [f64; 3]) -> bool {
    let friction = if c.ai().on_ground { atomic_data::block_def_for_state(c.state(affecting_block(c))).slipperiness } else { 1.0 };
    let f1 = friction * 0.91f32;
    let on_ground = c.ai().on_ground;
    let speed = c.ai().speed;
    let amount = if on_ground { speed * (0.216_000_02f32 / (friction * friction * friction)) } else { 0.02 };
    move_relative(c, amount, input);
    let climbing = on_climbable(c);
    if climbing {
        c.aim().fall_distance = 0.0;
        let k = 0.15f32 as f64;
        let m = c.mm();
        m.vx = m.vx.clamp(-k, k);
        m.vz = m.vz.clamp(-k, k);
        m.vy = m.vy.max(-k);
    }
    if !do_move(c) {
        return false;
    }
    let a = c.ai();
    if (a.h_collision || a.jumping) && (on_climbable(c) || a.was_in_powder_snow && has_tag(c.m(), "powder_snow_walkable_mobs")) {
        c.mm().vy = 0.2;
    }
    let lev = c.m().ext.as_ref().map_or(0, |e| e.effects.level(effect_id::LEVITATION));
    let g = gravity(c);
    let flying = matches!(c.name(), "bee" | "parrot" | "happy_ghast");
    let slides = c.ai().frictionless;
    let m = c.mm();
    let mut y = m.vy;
    if lev > 0 {
        y += (0.05 * lev as f64 - y) * 0.2;
    } else {
        y -= g;
    }
    if slides {
        m.vy = y;
        return true;
    }
    m.vx *= f1 as f64;
    m.vz *= f1 as f64;
    m.vy = y * if flying { f1 as f64 } else { 0.98f32 as f64 };
    true
}

fn travel_fluid(c: &mut Cx, input: [f64; 3]) -> bool {
    let falling = c.m().vy <= 0.0;
    let y0 = c.m().y;
    let g = gravity(c);
    let sink = |c: &mut Cx| {
        if g != 0.0 {
            let m = c.mm();
            m.vy = if falling && (m.vy - 0.005).abs() >= 0.003 && (m.vy - g / 16.0).abs() < 0.003 { -0.003 } else { m.vy - g / 16.0 };
        }
    };
    if c.ai().in_water {
        let mut f = match c.name() {
            "skeleton_horse" => 0.96,
            "polar_bear" => 0.98,
            _ => 0.8f32,
        };
        let mut f1 = 0.02f32;
        let mut e = c.attr(attr::WATER_MOVEMENT_EFFICIENCY) as f32;
        if !c.ai().on_ground {
            e *= 0.5;
        }
        if e > 0.0 {
            f += (0.546_000_06 - f) * e;
            f1 += (c.ai().speed - f1) * e;
        }
        if c.m().ext.as_ref().is_some_and(|e| e.effects.has(effect_id::DOLPHINS_GRACE)) {
            f = 0.96;
        }
        move_relative(c, f1, input);
        if !do_move(c) {
            return false;
        }
        if c.ai().h_collision && on_climbable(c) {
            c.mm().vy = 0.2;
        }
        let m = c.mm();
        m.vx *= f as f64;
        m.vy *= 0.8f32 as f64;
        m.vz *= f as f64;
        sink(c);
    } else {
        move_relative(c, 0.02, input);
        if !do_move(c) {
            return false;
        }
        let threshold = if c.dims().2 < 0.4 { 0.0 } else { 0.4 };
        let m = c.mm();
        m.vx *= 0.5;
        m.vz *= 0.5;
        if c.ai().lava_h <= threshold {
            c.mm().vy *= 0.8f32 as f64;
            sink(c);
        } else {
            c.mm().vy *= 0.5;
        }
        c.mm().vy -= g / 4.0;
    }
    if c.ai().h_collision {
        // isFree: nothing solid or liquid where the mob would climb out
        let v = c.vel();
        let b = c.bb().moved([v[0], v[1] + 0.6f32 as f64 - c.m().y + y0, v[2]]);
        if block_collisions(c.w(), &b).is_empty() && !liquid_in(c, &b) {
            c.mm().vy = 0.3f32 as f64;
        }
    }
    true
}

pub fn liquid_in(c: &Cx, b: &Aabb) -> bool {
    let r = |lo: f64, hi: f64| lo.floor() as i32..=(hi.ceil() as i32 - 1);
    r(b.min[0], b.max[0]).any(|x| {
        r(b.min[1], b.max[1]).any(|y| r(b.min[2], b.max[2]).any(|z| state_bits::fluid_kind(c.state(BlockPos::new(x, y, z))) != 0))
    })
}

/// `applyEffectsFromBlocks`: stepping on and being inside blocks.
fn block_effects(c: &mut Cx) -> bool {
    let name = c.name();
    let fire_immune = c.m().def().flags & atomic_data::entity_flags::FIRE_IMMUNE != 0;
    let mut touched: Vec<(BlockPos, u16)> = Vec::new();
    if c.ai().on_ground {
        let on = on_pos(c, 0.2f32 as f64);
        let st = c.state(on);
        if contact::touchy(st) & contact::STEP != 0 {
            let id = c.id;
            c.rt.stands_on(c.g, id, on, st);
        }
        if name_of(st) == "magma_block" && !fire_immune && !c.hurt_me(1.0, "hot_floor") {
            return false;
        }
    }
    let b = c.bb().deflate(1.0e-5);
    let (lo, hi) = (b.min.map(|v| v.floor() as i32), b.max.map(|v| v.floor() as i32));
    let old = c.ai().old;
    let p = c.pos();
    let mut seen = 0u32;
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                let q = BlockPos::new(x, y, z);
                let st = c.state(q);
                if blocks::is_air(st) {
                    continue;
                }
                if contact::touchy(st) & contact::INSIDE != 0 {
                    touched.push((q, st));
                }
                let n = name_of(st);
                let bit = |i: u32| 1u32 << i;
                match n {
                    "cobweb" if name != "spider" && name != "cave_spider" && name != "wither" => {
                        c.stuck([0.25, 0.05f32 as f64, 0.25]);
                    }
                    "sweet_berry_bush" if !matches!(name, "fox" | "bee") => {
                        c.stuck([0.8f32 as f64, 0.75, 0.8f32 as f64]);
                        let (dx, dz) = ((old[0] - p[0]).abs(), (old[2] - p[2]).abs());
                        if prop(st, "age") != Some("0") && (dx >= 0.003f32 as f64 || dz >= 0.003f32 as f64) {
                            seen |= bit(0);
                        }
                    }
                    "powder_snow" => {
                        if name_of(c.state(c.block())) == "powder_snow" {
                            c.stuck([0.9f32 as f64, 1.5, 0.9f32 as f64]);
                        }
                        let immune = has_tag(c.m(), "freeze_immune_entity_types");
                        let a = c.aim();
                        a.in_powder_snow = true;
                        if !immune && seen & bit(1) == 0 {
                            a.frozen_ticks = (a.frozen_ticks + 1).min(140 + 1);
                        }
                        seen |= bit(1);
                    }
                    "honey_block" => {
                        let (w, v) = (c.dims().0, c.vel());
                        let q = BlockPos::new(x, y, z);
                        if !c.ai().on_ground && crate::vanilla::entity_tick::slides_down(q, &p, w, v[1]) {
                            c.set_vel(crate::vanilla::entity_tick::slid(v));
                            c.aim().fall_distance = 0.0;
                            if c.rng().int(5) == 0 {
                                c.sound("block.honey_block.slide", 1.0, 1.0);
                            }
                            if c.rng().int(5) == 0 {
                                c.event(53);
                            }
                        }
                    }
                    "cactus" => seen |= bit(2),
                    "fire" => seen |= bit(3),
                    "soul_fire" => seen |= bit(4),
                    "campfire" if prop(st, "lit") == Some("true") => seen |= bit(5),
                    "soul_campfire" if prop(st, "lit") == Some("true") => seen |= bit(6),
                    "wither_rose" => seen |= bit(7),
                    "bubble_column" => {
                        let drag = prop(st, "drag") == Some("true");
                        let open = blocks::is_air(c.state(BlockPos::new(x, y + 1, z)));
                        let m = c.mm();
                        m.vy = match (open, drag) {
                            (true, true) => (m.vy - 0.03).max(-0.9),
                            (true, false) => (m.vy + 0.1).min(1.8),
                            (false, true) => (m.vy - 0.03).max(-0.3),
                            (false, false) => (m.vy + 0.06).min(0.7),
                        };
                        c.aim().fall_distance = 0.0;
                    }
                    _ if state_bits::fluid_kind(st) == 2 => {
                        let top = y as f64 + state_bits::fluid_amount(st) as f64 / 9.0;
                        if top > b.min[1] {
                            seen |= bit(8);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    for (q, st) in touched {
        let id = c.id;
        c.rt.is_inside(c.g, id, q, st);
    }
    if seen == 0 {
        return true;
    }
    let on = |i: u32| seen >> i & 1 != 0;
    if on(0) && !c.hurt_me(1.0, "sweet_berry_bush") || on(2) && !c.hurt_me(1.0, "cactus") {
        return false;
    }
    if !fire_immune {
        let m = c.mm();
        if on(3) || on(4) {
            super::set_alight(m, 160);
        }
        if on(8) {
            super::set_alight(m, 300);
        }
        for (i, dmg, kind) in [(3, 1.0, "in_fire"), (4, 2.0, "in_fire"), (5, 1.0, "campfire"), (6, 2.0, "campfire"), (8, 4.0, "lava")] {
            if on(i) && !c.hurt_me(dmg, kind) {
                return false;
            }
        }
    }
    if on(7) && c.difficulty() != 0 && !matches!(name, "wither" | "wither_skeleton") {
        let (id, now) = (c.id, c.now);
        let _ = now;
        c.rt.add_effect(c.g, id, effect_id::WITHER, 0, 40);
    }
    true
}

/// `!level.noCollision(mob)`
pub fn blocked(c: &Cx) -> bool {
    !block_collisions_for(c.w(), &c.bb(), Stance::at(c.m().y)).is_empty()
}

/// `LivingEntity.pushEntities`
fn push_entities(c: &mut Cx) {
    let name = c.name();
    if matches!(name, "bat" | "ender_dragon") || super::warden::underground(c.m()) {
        return;
    }
    let bb = c.bb();
    let near: Vec<Ent> = c.mobs_in(&bb).filter(|e| !e.stand()).chain(c.players().filter(|p| !p.spectator() && p.alive && p.bb().intersects(&bb))).take(32).collect();
    let near: Vec<Ent> = if c.m().rider.is_some() || c.m().vehicle.is_some() {
        let root = c.g.root_vehicle(c.id);
        near.into_iter().filter(|e| c.g.root_vehicle(e.id) != root).collect()
    } else {
        near
    };
    let rides = c.m().vehicle;
    let mut carts = Vec::new();
    if !c.g.vehicles.is_empty() {
        let near_by = Aabb { min: bb.min.map(|v| v - 0.5), max: bb.max.map(|v| v + 0.5) };
        if crate::vanilla::minecart::carts_near(c.g, c.dim, &near_by, rides).iter().any(|v| *v < c.id) {
            c.g.riding.pushes.push((c.id, 8usize.saturating_sub(near.len())));
        }
        carts = crate::vanilla::minecart::carts_near(c.g, c.dim, &bb, rides);
    }
    if near.is_empty() && carts.is_empty() {
        return;
    }
    let cram = c.g.rules(c.dim).get_int(crate::vanilla::gamerules::rule::MAX_ENTITY_CRAMMING);
    if cram > 0 && (near.len() + carts.len()) as i32 > cram - 1 && c.rng().int(4) == 0 && !c.hurt_me(6.0, "cramming") {
        return;
    }
    // Paper: at most 8 collisions per entity and tick
    let left = 8usize.saturating_sub(near.len());
    for id in carts.into_iter().filter(|v| *v > c.id).take(left) {
        crate::vanilla::minecart::push_cart(c.g, id, c.id);
    }
    for e in near.into_iter().take(8) {
        if e.player && matches!(name, "parrot") {
            continue;
        }
        if name == "warden" {
            super::warden::pushed(c, &e);
        }
        if name == "iron_golem" && !e.player {
            super::special::golem_bump(c, &e);
        }
        if let Some((x, z)) = push_apart((c.m().x, c.m().z), (e.x, e.z)) {
            // entity.push(this): the other one moves away, this one back
            if let Some(p) = c.g.players.get_mut(&e.id).filter(|_| e.player) {
                (p.pushed[0], p.pushed[1]) = (p.pushed[0] + x, p.pushed[1] + z);
            }
            if !e.player {
                if let Some(i) = super::index_of(c.g, e.id).filter(|i| c.g.mobs[*i].rider.is_none() && c.g.mobs[*i].sleeping().is_none()) {
                    let m = &mut c.g.mobs[i];
                    m.vx += x;
                    m.vz += z;
                    if let Some(a) = &mut m.ai {
                        a.impulse = true;
                    }
                }
            }
            if c.m().rider.is_none() {
                let m = c.mm();
                m.vx -= x;
                m.vz -= z;
                c.aim().impulse = true;
            }
        }
        if e.player {
            super::special::touch_player(c, &e);
            if !c.sync() {
                return;
            }
        }
    }
}

/// `Entity.push(Entity)`: how far `a` moves `b` away; `a` gets the opposite.
pub fn push_apart(a: (f64, f64), b: (f64, f64)) -> Option<(f64, f64)> {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let max = dx.abs().max(dz.abs());
    if max < 0.01f32 as f64 {
        return None;
    }
    let d = max.sqrt();
    let k = (1.0 / d).min(1.0);
    let part = |v: f64| v / d * k * 0.05f32 as f64;
    Some((part(dx), part(dz)))
}

impl crate::tenant::TenantRuntime {
    /// `LivingEntity.pushEntities` of a player.
    pub(crate) fn player_push(&self, g: &mut crate::tenant::TenantInner, eid: i32) {
        let Some(p) = g.players.get(&eid).filter(|p| p.gamemode != 3 && !p.vitals.is_dead && p.sleep.bed.is_none()) else { return };
        if g.mobs.is_empty() && g.vehicles.is_empty() {
            return;
        }
        let mut me = super::player_ent(p);
        // It moves with what pushed it, until the end of its tick.
        let mut v = p.pushed.map(|v| if v.abs() < 0.003 { 0.0 } else { v });
        (me.x, me.z) = (me.x + v[0], me.z + v[1]);
        let drag = (0.6f32 * 0.91f32) as f64;
        v = v.map(|v| v * drag);
        let (dim, bb) = (p.dimension, me.bb());
        let mut left = 8;
        let rides = g.vehicle_of(eid).map(|v| g.root_vehicle(v));
        for m in g.mobs.iter_mut().filter(|m| m.dimension == dim && m.health > 0.0 && (m.x - me.x).abs() < 16.0 && (m.z - me.z).abs() < 16.0) {
            if left == 0 {
                break;
            }
            if matches!(m.def().name, "bat" | "ender_dragon") || crate::vanilla::armor_stand::is_stand(m) || rides == Some(m.entity_id) || !super::mob_ent(m).bb().intersects(&bb) {
                continue;
            }
            left -= 1;
            if let Some((x, z)) = push_apart((me.x, me.z), (m.x, m.z)) {
                m.vx += x;
                m.vz += z;
                if let Some(a) = &mut m.ai {
                    a.impulse = true;
                }
                (v[0], v[1]) = (v[0] - x, v[1] - z);
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.pushed = v;
        }
        if g.vehicles.iter().any(crate::vanilla::minecart::is_cart) {
            g.riding.pushes.push((eid, left));
        }
    }
}

impl Cx<'_> {
    /// `makeStuckInBlock`
    pub fn stuck(&mut self, by: [f64; 3]) {
        let a = self.aim();
        a.fall_distance = 0.0;
        a.stuck = by;
    }

    /// Damage without an attacker; false when it killed the mob.
    pub fn hurt_me(&mut self, amount: f32, kind: &str) -> bool {
        let r = self.rt.hurt_mob_at(self.g, self.i, amount, damage_id(kind), &Blame::default());
        if r.died {
            let seed = self.rng().next();
            self.rt.kill_mob_locked(self.g, self.i, None, seed);
            return false;
        }
        true
    }

    /// `isInRain`: raining on the feet or the head.
    pub fn in_rain(&self) -> bool {
        self.g.raining(self.dim) && self.dim.is_overworld() && {
            let b = self.block();
            self.sky(b) || self.sky(BlockPos::new(b.x, (self.m().y + self.dims().1).floor() as i32, b.z))
        }
    }

    /// Hit another living entity; true when it took damage.
    pub fn hurt(&mut self, e: &Ent, amount: f32, kind: &str) -> bool {
        if e.player {
            return self.rt.damage_player_locked(self.g, e.id, amount, damage_id(kind), Some(self.id));
        }
        let Some(i) = super::index_of(self.g, e.id) else { return false };
        let from = Blame::of(self.g, Some(self.id));
        let r = self.rt.hurt_mob_at(self.g, i, amount, damage_id(kind), &from);
        if r.died {
            let seed = self.rng().next();
            self.rt.kill_mob_locked(self.g, i, Some(self.id), seed);
            self.sync();
        }
        r.hurt
    }

    /// `doHurtTarget` of golems and bees, which only care for the damage
    fn blow(&mut self, e: &Ent, amount: f32, kind: &str) -> bool {
        let hit = self.hurt(e, amount, kind);
        if hit && self.sync() {
            self.post_attack(e.id);
        }
        hit
    }

    /// `doHurtTarget`
    pub fn attack(&mut self, e: &Ent) -> bool {
        let f = self.attr(attr::ATTACK_DAMAGE) as f32;
        let hit = match self.name() {
            "iron_golem" => {
                self.event(4);
                let f = if f as i32 > 0 { f / 2.0 + self.rng().int(f as i32) as f32 } else { f };
                let hit = self.blow(e, f, "mob_attack");
                if hit {
                    let id = crate::vanilla::attributes::attr_id("knockback_resistance").unwrap_or(0);
                    if let Some(i) = super::index_of(self.g, e.id) {
                        let up = 0.4f32 as f64 * (1.0 - super::attribute(&self.g.mobs[i], id)).max(0.0);
                        self.g.mobs[i].vy += up;
                    } else if let Some(p) = self.g.players.get(&e.id) {
                        let up = 0.4f32 as f64 * (1.0 - crate::vanilla::living::player_attribute(p, "knockback_resistance")).max(0.0);
                        self.g.shift_player(e.id, [0.0, up, 0.0]);
                    }
                }
                self.sound("entity.iron_golem.attack", 1.0, 1.0);
                hit
            }
            "bee" => self.blow(e, f as i32 as f32, "sting"),
            n => {
                if n == "ravager" {
                    super::ravager::bites(self);
                }
                self.strike(e)
            }
        };
        if hit && self.alive() {
            super::special::struck(self, e);
        }
        hit
    }

    /// `Mob.doHurtTarget`
    fn strike(&mut self, e: &Ent) -> bool {
        let mut f = self.attr(attr::ATTACK_DAMAGE) as f32;
        if let MobExtra::Slime { size } = self.m().extra {
            f = size as f32;
        }
        let weapon = self.m().equipment.as_ref().map_or(super::ItemStack::EMPTY, |e| e[0]);
        f += crate::vanilla::enchants::damage_bonus(self.g, &weapon, e.id);
        if !self.hurt(e, f, "mob_attack") {
            return false;
        }
        // playAttackSound
        match self.name() {
            "axolotl" => self.sound("entity.axolotl.attack", 1.0, 1.0),
            "dolphin" => self.sound("entity.dolphin.attack", 1.0, 1.0),
            "panda" => self.sound("entity.panda.bite", 1.0, 1.0),
            "creaking" => {
                let voice = super::sounds::voice_pitch(self);
                self.sound("entity.creaking.attack", 1.0, voice);
            }
            _ => {}
        }
        let kb = self.attr(attr::ATTACK_KNOCKBACK) + weapon.enchant_level_by_name("knockback") as f64;
        if kb > 0.0 {
            let yaw = self.m().yaw * RAD;
            self.knock(e.id, kb * 0.5, sin(yaw) as f64, -cos(yaw) as f64);
            let m = self.mm();
            m.vx *= 0.6;
            m.vz *= 0.6;
        }
        self.post_attack(e.id);
        true
    }

    /// `EnchantmentHelper.doPostAttackEffects` after a blow of this mob.
    pub fn post_attack(&mut self, victim: i32) {
        let from = Blame::of(self.g, Some(self.id));
        let weapon = self.m().equipment.as_ref().map(|e| e[0]);
        self.rt.post_attack(self.g, victim, &from, weapon);
        self.sync();
    }

    /// `LivingEntity.knockback` on another entity.
    pub fn knock(&mut self, id: i32, strength: f64, x: f64, z: f64) {
        if let Some(i) = super::index_of(self.g, id) {
            let on_ground = self.g.mobs[i].ai.as_ref().is_none_or(|a| a.on_ground);
            let mut r = super::Rng(self.rng().next());
            crate::vanilla::cmd_misc::mob_knockback(&mut self.g.mobs[i], on_ground, strength, [x, z], || r.f64());
        } else {
            self.g.push_player(id, strength, [x, z]);
        }
    }

    /// `swing(MAIN_HAND)`
    pub fn swing(&mut self) {
        self.swing_with(0);
    }

    /// `swing(OFF_HAND)`
    pub fn swing_off(&mut self) {
        self.swing_with(3);
    }

    fn swing_with(&mut self, what: u8) {
        let id = self.id;
        self.aim().swing = 6;
        let p = atomic_protocol::types::build_packet(atomic_protocol::ids::play_cb::ANIMATE, self.rt.compression(), |w| {
            w.write_varint(id);
            w.write_u8(what);
        });
        self.g.to_watchers(id, p);
    }
}
