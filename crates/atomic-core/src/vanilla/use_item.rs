//! `ServerPlayerGameMode.useItem` and the using-item state machine: consumables, bows,
//! crossbows, tridents, throwables, shields, horns and equipment swaps.

use atomic_world::sculk::Event;
use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::placement::ordered_by_nearest;
use atomic_world::section::SectionInterner;
use atomic_world::Dimension;

use super::projectile::{PICKUP_ALLOWED, PICKUP_CREATIVE};
use crate::combat::{effect_flag, effect_id, ActiveEffect};
use crate::mob_ai::{ArrowProjectile, ProjectileKind};
use crate::tenant::{shoot_from_rotation, TenantInner, TenantRuntime};
use crate::worlds::config::Spot;
use atomic_plugin_api::TeleportCause;

pub(crate) fn name_of(s: &ItemStack) -> &'static str {
    if s.is_empty() {
        "air"
    } else {
        items::item_name(s.item_id)
    }
}

fn is_arrow(n: &str) -> bool {
    matches!(n, "arrow" | "tipped_arrow" | "spectral_arrow")
}

fn stack(name: &str, n: u8) -> ItemStack {
    atomic_data::item_id_by_name(name).map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, n))
}

/// `CrossbowItem.getChargeDuration`.
fn charge_duration(s: &ItemStack) -> u64 {
    let qc = s.enchant_level_by_name("quick_charge") as f32;
    ((1.25 - 0.25 * qc) * 20.0).floor().max(0.0) as u64
}

fn eye_height(pose: u8) -> f64 {
    match pose {
        5 => 1.27,
        1 | 3 | 4 => 0.4,
        _ => 1.62,
    }
}

impl TenantInner {
    /// `ItemCooldowns.isOnCooldown`
    pub(crate) fn cools_down(&self, eid: i32, s: &ItemStack) -> bool {
        let Some(p) = self.players.get(&eid).filter(|p| !p.item_cooldowns.is_empty()) else { return false };
        let (key, now) = (super::traits::cooldown_group(s), p.vitals.tick_count as u64);
        p.item_cooldowns.iter().any(|(i, t)| *i == key && *t > now)
    }
}

impl TenantRuntime {
    pub(crate) fn player_sound(&self, g: &TenantInner, eid: i32, name: &str, source: i32, vol: f32, pitch: f32, except: bool) {
        if let Some(p) = g.players.get(&eid) {
            g.play_sound(p.dimension, (p.x, p.y, p.z), name, source, vol, pitch, except.then_some(eid), self.compression);
        }
    }

    /// `ItemCooldowns.addCooldown`.
    pub(crate) fn add_cooldown(&self, g: &mut TenantInner, eid: i32, s: &ItemStack, ticks: i32) {
        let group = super::traits::cooldown_group(s);
        if let Some(p) = g.players.get_mut(&eid) {
            let now = p.vitals.tick_count as u64;
            p.item_cooldowns.retain(|(i, _)| *i != group);
            let _ = p.tx.try_send(encode_cooldown(&group, ticks, self.compression));
            p.item_cooldowns.push((group, now + ticks.max(0) as u64));
        }
    }

    /// `UseCooldown.apply`
    fn cool(&self, g: &mut TenantInner, eid: i32, s: &ItemStack) {
        if let Some(t) = super::traits::cooldown(s) {
            self.add_cooldown(g, eid, s, t);
        }
    }

    pub(crate) fn start_using(&self, g: &mut TenantInner, eid: i32, hand: u8) {
        let s = self.hand_item(g, eid, hand);
        if let Some(p) = g.players.get_mut(&eid) {
            let now = p.vitals.tick_count as u64;
            if s.is_empty() || p.use_item_start_tick.is_some() {
                return;
            }
            p.use_item_start_tick = Some(now);
            p.use_hand = hand;
            p.use_item_id = s.item_id;
        }
    }

    pub(crate) fn stop_using(&self, g: &mut TenantInner, eid: i32) {
        let was = g.players.get_mut(&eid).is_some_and(|p| {
            p.vitals.is_blocking = false;
            p.use_item_start_tick.take().is_some()
        });
        if was {
            g.entity_event(Event::ItemInteractFinish, eid, eid);
        }
    }

    /// `Player.getProjectile(weapon)`: (inventory slot, ammo) or the creative default arrow.
    fn find_ammo(&self, g: &TenantInner, eid: i32, crossbow: bool) -> Option<(Option<usize>, ItemStack)> {
        let p = g.players.get(&eid)?;
        let ok = |s: &ItemStack| !s.is_empty() && is_arrow(name_of(s));
        let held = 36 + p.held_slot as usize % 9;
        // held projectiles: off hand first (fireworks only for crossbows)
        for i in [45, held] {
            let s = p.inventory.slots[i];
            if ok(&s) || (crossbow && name_of(&s) == "firework_rocket") {
                return Some((Some(i), s));
            }
        }
        // Inventory order: hotbar, main, then offhand
        for i in (36..45).chain(9..36).chain([45]) {
            if ok(&p.inventory.slots[i]) {
                return Some((Some(i), p.inventory.slots[i]));
            }
        }
        (p.gamemode == 1).then(|| (None, stack("arrow", 1)))
    }

    /// `Item.use(level, player, hand)`.
    pub(crate) fn use_item(&self, g: &mut TenantInner, eid: i32, hand: u8, interner: &SectionInterner) {
        let s = self.hand_item(g, eid, hand);
        let Some(p) = g.players.get(&eid) else { return };
        if p.gamemode == 3 || s.is_empty() || p.vitals.is_dead || g.cools_down(eid, &s) {
            return;
        }
        if !self.may_use_item(g, eid, hand) {
            // The client has begun already.
            g.resend_hand(eid, hand);
            return;
        }
        self.used_an_item(g, eid, hand, &s);
        let Some(p) = g.players.get(&eid) else { return };
        let (dim, gliding, mode, food) = (p.dimension, p.is_gliding, p.gamemode, p.vitals.food);
        if let Some(r) = self.item_use_raycast(g, eid, hand, interner) {
            if r == super::interact::Use::Success {
                self.award_used(g, eid, &s);
            }
            return;
        }
        let n = name_of(&s);
        let throw_pitch = |g: &mut TenantInner| 0.4 / (g.world_for_mut(dim).rand_f32() * 0.4 + 0.8);
        match n {
            "bow" => {
                if self.find_ammo(g, eid, false).is_some() {
                    self.start_using(g, eid, hand);
                }
            }
            "crossbow" => {
                let charged = s.extra().map(|e| e.charged.clone()).unwrap_or_default();
                if !charged.is_empty() {
                    if !self.may_shoot(g, eid, hand, &s, 1.0) {
                        g.resend_hand(eid, hand);
                        return;
                    }
                    self.shoot_crossbow(g, eid, hand, s, &charged);
                    self.has_shot(g, eid, hand, &s, 1.0);
                } else if self.find_ammo(g, eid, true).is_some() {
                    self.start_using(g, eid, hand);
                }
            }
            "trident" => {
                let broken = s.next_damage_breaks();
                let riptide = s.enchant_level_by_name("riptide") > 0;
                if !broken && (!riptide || self.wet(g, eid)) {
                    self.start_using(g, eid, hand);
                }
            }
            "ender_pearl" | "snowball" | "egg" | "blue_egg" | "brown_egg" | "experience_bottle" | "splash_potion" | "lingering_potion" | "wind_charge" => {
                let (kind, power, up, snd) = match n {
                    "ender_pearl" => (ProjectileKind::EnderPearl, 1.5, 0.0, "entity.ender_pearl.throw"),
                    "snowball" => (ProjectileKind::Snowball, 1.5, 0.0, "entity.snowball.throw"),
                    "experience_bottle" => (ProjectileKind::ExperienceBottle, 0.7, -20.0, "entity.experience_bottle.throw"),
                    "splash_potion" => (ProjectileKind::Potion { lingering: false }, 0.5, -20.0, "entity.splash_potion.throw"),
                    "lingering_potion" => (ProjectileKind::Potion { lingering: true }, 0.5, -20.0, "entity.lingering_potion.throw"),
                    "wind_charge" => (ProjectileKind::WindCharge, 1.5, 0.0, "entity.wind_charge.throw"),
                    _ => (ProjectileKind::Egg, 1.5, 0.0, "entity.egg.throw"),
                };
                let eye_off = if n == "wind_charge" { 0.0 } else { -0.1 };
                self.shoot_from_player(g, eid, kind, 0.0, power, 1.0, up, eye_off, |a| {
                    a.item = s;
                    a.item.count = 1;
                });
                let pitch = throw_pitch(g);
                self.player_sound(g, eid, snd, 6, 0.5, pitch, false);
                if n != "experience_bottle" {
                    self.award_used(g, eid, &s);
                }
                self.consume_hand(g, eid, hand);
                self.after_use(g, eid, hand, &s);
            }
            "firework_rocket" => {
                if gliding {
                    // The rocket pulls the glider along, which its client works out by itself.
                    let pos = g.players.get(&eid).map(|p| [p.x, p.y, p.z]).unwrap_or_default();
                    self.launch_firework(g, dim, pos, &s, Some(eid), None);
                    self.award_used(g, eid, &s);
                    self.consume_hand(g, eid, hand);
                }
            }
            "fishing_rod" => {
                if g.hook_of(eid).is_none() {
                    self.award_used(g, eid, &s);
                }
                self.use_fishing_rod(g, eid, hand, s);
            }
            "goat_horn" => {
                self.award_used(g, eid, &s);
                self.start_using(g, eid, hand);
                let which = s.component("instrument").and_then(|c| {
                    let n = c.trim_matches('"').trim_start_matches("minecraft:").to_string();
                    ["ponder", "sing", "seek", "feel", "admire", "call", "yearn", "dream"].iter().position(|k| n == format!("{k}_goat_horn"))
                });
                self.player_sound(g, eid, &format!("item.goat_horn.sound.{}", which.unwrap_or(0)), 2, 16.0, 1.0, true);
                g.entity_event(Event::InstrumentPlay, eid, eid);
                self.add_cooldown(g, eid, &s, 140);
            }
            "spyglass" => {
                self.award_used(g, eid, &s);
                self.player_sound(g, eid, "item.spyglass.use", 7, 1.0, 1.0, true);
                self.start_using(g, eid, hand);
            }
            "writable_book" => self.award_used(g, eid, &s),
            "map" => self.use_empty_map(g, eid, hand),
            "ender_eye" => self.throw_eye(g, eid, hand),
            "knowledge_book" => self.read_knowledge(g, eid, hand, &s),
            "written_book" => {
                let (src, mut book) = (self.player_source(g, eid), s);
                if self.book_now(g, &src, &mut book) {
                    self.set_hand_item(g, eid, hand, book);
                    self.show_own_slots(g, eid);
                }
                if let Some(p) = g.players.get(&eid) {
                    let _ = p.tx.try_send(encode_open_book(hand as i32, self.compression));
                }
                self.award_used(g, eid, &s);
            }
            n if n == "bundle" || n.ends_with("_bundle") => self.start_using(g, eid, hand),
            _ => {
                // Item.use
                if let Some(c) = super::traits::consumable(&s) {
                    let hungry = super::traits::food(&s).is_none_or(|f| f.always || food < 20 || mode == 1);
                    if !hungry {
                        return;
                    }
                    if c.ticks > 0 {
                        self.start_using(g, eid, hand);
                    } else {
                        self.finish_consuming(g, eid, hand, s);
                    }
                } else if super::traits::equippable(&s).is_some_and(|e| e.swappable) {
                    if let Some(slot) = super::traits::armor_slot(&s) {
                        self.swap_with_equipment(g, eid, hand, slot, s);
                    }
                } else if super::traits::has(&s, "blocks_attacks") {
                    self.start_using(g, eid, hand);
                }
            }
        }
    }

    /// `KnowledgeBookItem.use`
    fn read_knowledge(&self, g: &mut TenantInner, eid: i32, hand: u8, s: &ItemStack) {
        self.consume_hand(g, eid, hand);
        let list = s.component("recipes").and_then(|c| super::nbt::parse_snbt(&c).ok());
        let Some(super::nbt::Tag::List(l)) = list else { return };
        let names: Vec<&str> = l.iter().filter_map(super::nbt::Tag::as_str).map(|n| n.trim_start_matches("minecraft:")).collect();
        // One recipe that does not exist spoils the book.
        if names.is_empty() || names.iter().any(|n| super::recipes::by_id(n).is_none()) {
            return;
        }
        self.award_recipes(g, eid, &names);
        self.award_used(g, eid, s);
    }

    /// `Equippable.swapWithEquipmentSlot`.
    fn swap_with_equipment(&self, g: &mut TenantInner, eid: i32, hand: u8, slot: usize, s: ItemStack) {
        let worn = g.players.get(&eid).map_or(ItemStack::EMPTY, |p| p.inventory.slots[slot]);
        let creative = g.players.get(&eid).is_some_and(|p| p.gamemode == 1);
        if worn.enchant_level_by_name("binding_curse") > 0 && !creative {
            return;
        }
        if (ItemStack { count: s.count, ..worn }) == s {
            return;
        }
        self.award_used(g, eid, &s);
        if s.count <= 1 {
            self.set_inv_slot(g, eid, slot, s);
            // What creative players put on they keep.
            self.set_hand_item(g, eid, hand, if worn.is_empty() && creative { s } else { worn });
        } else {
            let mut one = s;
            one.count = 1;
            self.set_inv_slot(g, eid, slot, one);
            self.consume_hand(g, eid, hand);
            self.give_or_drop(g, eid, worn);
        }
    }

    /// `isInWaterOrRain()`.
    pub(crate) fn wet(&self, g: &mut TenantInner, eid: i32) -> bool {
        let Some(p) = g.players.get(&eid) else { return false };
        let (dim, x, y, z) = (p.dimension, p.x, p.y, p.z);
        let w = g.world_for_mut(dim);
        let bp = |dy: f64| BlockPos::new(x.floor() as i32, (y + dy).floor() as i32, z.floor() as i32);
        [0.0, 1.0, 1.6].iter().any(|&d| atomic_world::fluids::Fluid::of(w.get_block(bp(d))).kind == atomic_world::fluids::WATER)
            || atomic_world::behavior::raining_at(w, bp(0.0))
            || atomic_world::behavior::raining_at(w, bp(1.8))
    }

    /// `Projectile.shootFromRotation` from the player's eyes (`up` offsets the pitch of the
    /// vertical component, as potions do).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shoot_from_player(
        &self,
        g: &mut TenantInner,
        eid: i32,
        kind: ProjectileKind,
        damage: f32,
        velocity: f32,
        inaccuracy: f32,
        up: f32,
        eye_off: f64,
        setup: impl FnOnce(&mut ArrowProjectile),
    ) {
        self.shoot_at_angle(g, eid, kind, damage, velocity, inaccuracy, up, eye_off, 0.0, setup)
    }

    #[allow(clippy::too_many_arguments)]
    fn shoot_at_angle(
        &self,
        g: &mut TenantInner,
        eid: i32,
        kind: ProjectileKind,
        damage: f32,
        velocity: f32,
        inaccuracy: f32,
        up: f32,
        eye_off: f64,
        yaw_off: f32,
        setup: impl FnOnce(&mut ArrowProjectile),
    ) {
        let Some(p) = g.players.get(&eid) else { return };
        let (dim, x, y, z, yaw, pitch, pose) = (p.dimension, p.x, p.y, p.z, p.yaw + yaw_off, p.pitch, p.pose);
        let seed = g.world_for_mut(dim).rand_u64();
        let mut v = shoot_from_rotation(yaw, pitch, velocity, inaccuracy, seed);
        if up != 0.0 {
            // the y component uses pitch + up before normalisation
            let r = std::f32::consts::PI / 180.0;
            let d = [(-(yaw * r).sin() * (pitch * r).cos()) as f64, (-((pitch + up) * r).sin()) as f64, ((yaw * r).cos() * (pitch * r).cos()) as f64];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let flat = shoot_from_rotation(yaw, pitch, velocity, 0.0, seed);
            for i in 0..3 {
                v[i] = v[i] - flat[i] + d[i] / l * velocity as f64;
            }
        }
        let mut a = ArrowProjectile::new(dim, kind, [x, y + eye_height(pose) + eye_off, z], v, damage);
        a.shooter_id = eid;
        setup(&mut a);
        self.launch(g, a);
    }

    /// `useAmmo`: take one projectile; (item, intangible).
    fn take_ammo(&self, g: &mut TenantInner, eid: i32, weapon: &ItemStack, slot: Option<usize>, ammo: ItemStack) -> (ItemStack, bool) {
        let creative = g.players.get(&eid).is_some_and(|p| p.gamemode == 1);
        let infinity = weapon.enchant_level_by_name("infinity") > 0 && name_of(&ammo) == "arrow";
        let mut one = ammo;
        one.count = 1;
        if creative || infinity {
            return (one, true);
        }
        if let Some(i) = slot {
            let mut left = ammo;
            left.count -= 1;
            self.set_inv_slot(g, eid, i, if left.count == 0 { ItemStack::EMPTY } else { left });
        }
        (one, false)
    }

    fn arrow_setup(weapon: ItemStack, ammo: ItemStack, intangible: bool, crit: bool) -> impl Fn(&mut ArrowProjectile) {
        move |a| {
            a.weapon = weapon;
            a.item = ammo;
            a.crit = crit;
            a.pickup = if intangible { PICKUP_CREATIVE } else { PICKUP_ALLOWED };
            a.fire = weapon.enchant_level_by_name("flame") > 0;
        }
    }

    /// `CrossbowItem.performShooting`.
    fn shoot_crossbow(&self, g: &mut TenantInner, eid: i32, hand: u8, mut weapon: ItemStack, charged: &[items::Inside]) {
        let creative = g.players.get(&eid).is_some_and(|p| p.gamemode == 1);
        self.criterion_item(g, eid, "shot_crossbow", &weapon);
        self.award_used(g, eid, &weapon);
        weapon.modify_extra(|e| e.charged.clear());
        self.set_hand_item(g, eid, hand, weapon);
        let pierce = weapon.enchant_level_by_name("piercing");
        // processProjectileSpread: multishot spreads by 10 degrees
        for (i, inside) in charged.iter().enumerate() {
            let ammo = inside.item;
            let angle = match i {
                0 => 0.0,
                1 => 10.0,
                _ => -10.0,
            };
            if name_of(&ammo) == "firework_rocket" {
                // CrossbowItem.getShotPitch and createProjectile: straight ahead, 1.6 blocks a tick
                if let Some(p) = g.players.get(&eid) {
                    let (yaw, pitch) = (((p.yaw + angle) as f64).to_radians(), (p.pitch as f64).to_radians());
                    let v = [-yaw.sin() * pitch.cos() * 1.6, -pitch.sin() * 1.6, yaw.cos() * pitch.cos() * 1.6];
                    let (dim, at) = (p.dimension, [p.x, p.y + super::player_move::dims(p).2 - 0.15f32 as f64, p.z]);
                    self.launch_firework(g, dim, at, &ammo, None, Some(v));
                }
            } else {
                let kind = ProjectileKind::Arrow { punch: 0, flame: false, pierce_left: pierce };
                let setup = Self::arrow_setup(weapon, ammo, creative || i > 0, true);
                self.shoot_at_angle(g, eid, kind, 2.0, 3.15, 1.0, 0.0, -0.1, angle, setup);
            }
            self.hurt_hand(g, eid, hand, if name_of(&ammo) == "firework_rocket" { 3 } else { 1 });
        }
        self.player_sound(g, eid, "item.crossbow.shoot", 7, 1.0, 1.0, false);
    }

    /// `ServerboundPlayerAction.RELEASE_USE_ITEM`: `releaseUsing`.
    pub(crate) fn release_using(&self, g: &mut TenantInner, eid: i32) {
        let using = |p: &crate::tenant::ConnectedPlayer| Some((p.use_item_start_tick?, p.use_hand, p.vitals.tick_count as u64));
        let Some((start, hand, now)) = g.players.get(&eid).and_then(using) else { return };
        let held = now.saturating_sub(start) as i32;
        let s = self.hand_item(g, eid, hand);
        let creative = g.players.get(&eid).is_some_and(|p| p.gamemode == 1);
        match name_of(&s) {
            "bow" => {
                let f = held as f32 / 20.0;
                let power = ((f * f + f * 2.0) / 3.0).min(1.0);
                if power >= 0.1 {
                    let ammo = self.find_ammo(g, eid, false);
                    if ammo.is_some() && !self.may_shoot(g, eid, hand, &s, power) {
                        // The client has shot already.
                        ammo.and_then(|a| a.0).into_iter().for_each(|slot| g.resend_slot(eid, slot));
                    } else if let Some((slot, ammo)) = self.find_ammo(g, eid, false) {
                        let (ammo, intangible) = self.take_ammo(g, eid, &s, slot, ammo);
                        let kind = ProjectileKind::Arrow { punch: 0, flame: false, pierce_left: 0 };
                        let setup = Self::arrow_setup(s, ammo, intangible, power == 1.0);
                        self.shoot_from_player(g, eid, kind, 2.0, power * 3.0, 1.0, 0.0, -0.1, setup);
                        self.hurt_hand(g, eid, hand, 1);
                        let r = g.world_for_mut(Dimension::OVERWORLD).rand_f32();
                        self.award_used(g, eid, &s);
                        self.player_sound(g, eid, "entity.arrow.shoot", 7, 1.0, 1.0 / (r * 0.4 + 1.2) + power * 0.5, false);
                        self.has_shot(g, eid, hand, &s, power);
                    }
                }
            }
            "trident" if held >= 10 => {
                let riptide = s.enchant_level_by_name("riptide");
                let flies = riptide == 0 || self.wet(g, eid) && !s.next_damage_breaks();
                if flies && !self.may_shoot(g, eid, hand, &s, 1.0) {
                    g.resend_hand(eid, hand);
                    return self.stop_using(g, eid);
                }
                if riptide > 0 {
                    if flies {
                        self.award_used(g, eid, &s);
                        self.hurt_hand(g, eid, hand, 1);
                        let strength = 1.5 + 0.75 * (riptide as f64 - 1.0);
                        // Its own client flies by itself; the others are told.
                        if let Some(p) = g.players.get(&eid) {
                            let (y, x) = ((p.yaw as f64).to_radians(), (p.pitch as f64).to_radians());
                            let v = [-y.sin() * x.cos() * strength, -x.sin() * strength, y.cos() * x.cos() * strength];
                            g.shift_player(eid, v);
                        }
                        if let Some(p) = g.players.get_mut(&eid) {
                            p.moves.spin = Some((20, s));
                            p.moves.watch.pushed([3.0, 3.0, 0.0]);
                        }
                        self.hops(g, eid);
                        let sound = format!("item.trident.riptide_{}", riptide.min(3));
                        if let Some(p) = g.players.get(&eid) {
                            g.play_sound_of(eid, p.dimension, (p.x, p.y, p.z), &sound, 7, 1.0, 1.0, self.compression);
                        }
                    }
                } else {
                    let mut thrown = s;
                    if !creative {
                        thrown.damage = thrown.damage.saturating_add(1);
                    }
                    let kind = ProjectileKind::Trident {
                        loyalty: s.enchant_level_by_name("loyalty"),
                        channeling: s.enchant_level_by_name("channeling") > 0,
                        item: thrown,
                    };
                    self.shoot_from_player(g, eid, kind, 8.0, 2.5, 1.0, 0.0, -0.1, |a| {
                        a.weapon = thrown;
                        a.item = thrown;
                        a.pickup = if creative { PICKUP_CREATIVE } else { PICKUP_ALLOWED };
                    });
                    self.consume_hand(g, eid, hand);
                    self.award_used(g, eid, &s);
                    self.player_sound(g, eid, "item.trident.throw", 7, 1.0, 1.0, false);
                }
                if flies {
                    self.has_shot(g, eid, hand, &s, 1.0);
                }
            }
            _ => {}
        }
        self.stop_using(g, eid);
    }

    /// `LivingEntity.updatingUsingItem` for every player using an item.
    pub(crate) fn tick_using(&self, g: &mut TenantInner, interner: &SectionInterner) {
        for p in g.players.values_mut().filter(|p| !p.item_cooldowns.is_empty()) {
            // ServerItemCooldowns.onCooldownEnded
            let now = p.vitals.tick_count as u64;
            p.item_cooldowns.retain(|(group, until)| {
                if *until <= now {
                    let _ = p.tx.try_send(encode_cooldown(group, 0, self.compression));
                }
                *until > now
            });
        }
        let active: Vec<(i32, u64, u8, i32, u64)> = g
            .players
            .values()
            .filter_map(|p| Some((p.entity_id, p.use_item_start_tick?, p.use_hand, p.use_item_id, p.vitals.tick_count as u64)))
            .collect();
        for (eid, start, hand, id, now) in active {
            let s = self.hand_item(g, eid, hand);
            if s.is_empty() || s.item_id != id {
                self.stop_using(g, eid);
                continue;
            }
            let elapsed = now.saturating_sub(start);
            self.criterion_item(g, eid, "using_item", &s);
            if let Some(c) = super::traits::consumable(&s) {
                let left = c.ticks as i64 - elapsed as i64;
                if left <= 0 {
                    self.finish_consuming(g, eid, hand, s);
                    self.stop_using(g, eid);
                } else if elapsed as i64 > (c.ticks as f32 * 0.21875) as i64 && left % 4 == 0 {
                    self.munch(g, eid, &c);
                }
            } else if name_of(&s) == "crossbow" {
                let dur = charge_duration(&s).max(1);
                if elapsed == (dur as f32 * 0.2).ceil() as u64 {
                    // EnchantmentEffectComponents.CROSSBOW_CHARGING_SOUNDS
                    let sound = match s.enchant_level_by_name("quick_charge") {
                        0 => "item.crossbow.loading_start".to_string(),
                        n => format!("item.crossbow.quick_charge_{}", n.min(3)),
                    };
                    self.player_sound(g, eid, &sound, 7, 0.5, 1.0, false);
                } else if elapsed == (dur as f32 * 0.5).ceil() as u64 && s.enchant_level_by_name("quick_charge") == 0 {
                    self.player_sound(g, eid, "item.crossbow.loading_middle", 7, 0.5, 1.0, false);
                }
                let loaded = s.extra().is_some_and(|e| !e.charged.is_empty());
                if elapsed >= dur && !loaded {
                    if let Some((slot, ammo)) = self.find_ammo(g, eid, true) {
                        let (one, _) = self.take_ammo(g, eid, &s, slot, ammo);
                        let n = if s.enchant_level_by_name("multishot") > 0 { 3 } else { 1 };
                        // the ammo may have come from the other hand
                        let mut w = self.hand_item(g, eid, hand);
                        w.modify_extra(|e| e.charged = vec![items::Inside { slot: 0, item: one }; n]);
                        self.set_hand_item(g, eid, hand, w);
                        self.player_sound(g, eid, "item.crossbow.loading_end", 7, 1.0, 1.0, false);
                    }
                }
            } else if name_of(&s) == "brush" {
                self.brush_tick(g, eid, hand, elapsed as i32, interner);
            } else if super::bundles::is_bundle(&s) {
                self.bundle_tick(g, eid, hand, elapsed);
                if elapsed >= super::bundles::USE_TICKS {
                    self.stop_using(g, eid);
                }
            } else if name_of(&s) == "goat_horn" && elapsed >= 140 || name_of(&s) == "spyglass" && elapsed >= 1200 {
                self.stop_using(g, eid);
            }
        }
    }

    /// `Consumable.emitParticlesAndSounds`; the one who eats hears it by itself.
    fn munch(&self, g: &mut TenantInner, eid: i32, c: &super::traits::Consumable) {
        let dim = g.players.get(&eid).map(|p| p.dimension).unwrap_or_default();
        let w = g.world_for_mut(dim);
        let (a, b, d) = (w.rand_int(2), w.rand_f32(), w.rand_f32());
        let (vol, pitch) = if c.drink { (0.5, 0.9 + 0.1 * b) } else { (0.5 + 0.5 * a as f32, 1.0 + 0.2 * (b - d)) };
        self.player_sound(g, eid, &c.sound, 7, vol, pitch, true);
    }

    /// `Consumable.onConsume` + `ItemStack.applyAfterUseComponentSideEffects`.
    fn finish_consuming(&self, g: &mut TenantInner, eid: i32, hand: u8, s: ItemStack) {
        let Some(c) = super::traits::consumable(&s) else { return };
        if !self.may_consume(g, eid, hand, &s) {
            g.resend_hand(eid, hand);
            return;
        }
        self.munch(g, eid, &c);
        self.award_used(g, eid, &s);
        self.criterion_item(g, eid, "consume_item", &s);
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(encode_entity_event(eid, 9, self.compression));
        }
        let dim = g.players.get(&eid).map(|p| p.dimension).unwrap_or_default();
        // PotionContents.onConsume
        if s.potion_id != 0 || s.component("potion_contents").is_some() {
            for e in super::clouds::doses(&super::clouds::contents_of(&s), super::clouds::duration_scale(&s, 1.0)) {
                if super::clouds::at_once(e.effect_id) {
                    self.instant_effect(g, eid, e.effect_id, e.amplifier, 1.0, Some(eid));
                } else {
                    self.give_effect(g, eid, e);
                }
            }
        }
        if let Some(f) = super::traits::food(&s) {
            let w = g.world_for_mut(dim);
            let (pitch, burp) = (1.0 + 0.4 * (w.rand_f32() - w.rand_f32()), 0.9 + 0.1 * w.rand_f32());
            self.player_sound(g, eid, &c.sound, 6, 1.0, pitch, false);
            if let Some(p) = g.players.get_mut(&eid) {
                p.vitals.eat(f.nutrition, f.saturation);
                p.vitals.sent_health.1 = -1;
            }
            self.player_sound(g, eid, "entity.player.burp", 7, 0.5, burp, false);
        }
        if let Some(a) = super::traits::get(&s, "ominous_bottle_amplifier").and_then(|t| t.as_f64()) {
            let e = ActiveEffect { effect_id: effect_id::BAD_OMEN, amplifier: a as u8, duration_ticks: 120_000, flags: effect_flag::ICON };
            self.give_effect(g, eid, e);
        }
        for (id, ticks) in s.extra().map(|e| e.stew_effects.clone()).unwrap_or_default() {
            self.add_effect(g, eid, id, 0, ticks);
        }
        self.consumed(g, eid, &c.effects);
        g.entity_event(if c.drink { Event::Drink } else { Event::Eat }, eid, eid);
        self.consume_hand(g, eid, hand);
        self.after_use(g, eid, hand, &s);
        self.has_consumed(g, eid, hand, &s);
        g.survival_dirty = true;
    }

    /// `ItemStack.applyAfterUseComponentSideEffects`; `s` is what was used.
    fn after_use(&self, g: &mut TenantInner, eid: i32, hand: u8, s: &ItemStack) {
        let creative = g.players.get(&eid).is_some_and(|p| p.gamemode == 1);
        // UseRemainder.convertIntoRemainder
        if let Some(r) = super::traits::remainder(s).filter(|_| !creative) {
            if self.hand_item(g, eid, hand).is_empty() {
                self.set_hand_item(g, eid, hand, r);
            } else {
                self.give_or_drop(g, eid, r);
            }
        }
        self.cool(g, eid, s);
    }

    /// `ItemStack.finishUsingItem` for a mob; what is left of it.
    pub(crate) fn mob_eats(&self, g: &mut TenantInner, i: usize, s: ItemStack) -> ItemStack {
        use super::traits::Outcome;
        let Some(c) = super::traits::consumable(&s) else { return s };
        let m = &g.mobs[i];
        let (id, dim, at) = (m.entity_id, m.dimension, (m.x, m.y, m.z));
        let r = g.world_for_mut(dim).rand_f32();
        g.play_sound(dim, at, &c.sound, 6, 1.0, 1.0 + 0.4 * (r - 0.5), None, self.compression);
        for o in super::traits::outcomes(&c.effects) {
            match o {
                Outcome::Give(l, chance) => {
                    if g.world_for_mut(dim).rand_f32() < chance {
                        l.into_iter().for_each(|e| self.add_effect(g, id, e.effect_id, e.amplifier, e.duration_ticks));
                    }
                }
                Outcome::Remove(l) => {
                    if let Some(x) = g.mobs[i].ext.as_mut() {
                        l.iter().filter_map(|n| atomic_data::status_effect_by_name(n)).for_each(|d| {
                            x.effects.remove(d.id);
                        });
                    }
                }
                Outcome::Clear => {
                    if let Some(x) = g.mobs[i].ext.as_mut() {
                        x.effects = Default::default();
                    }
                }
                Outcome::Sound(s) => g.play_sound(dim, at, &s, 6, 1.0, 1.0, None, self.compression),
                Outcome::Teleport(_) => {}
            }
        }
        g.entity_event(if c.drink { Event::Drink } else { Event::Eat }, id, id);
        let left = ItemStack { count: s.count.saturating_sub(1), ..s };
        let left = if left.count == 0 { ItemStack::EMPTY } else { left };
        super::traits::remainder(&s).filter(|_| left.is_empty()).unwrap_or(left)
    }

    /// `ConsumeEffect.apply` of all of them
    pub(crate) fn consumed(&self, g: &mut TenantInner, eid: i32, effects: &[super::nbt::Tag]) {
        use super::traits::Outcome;
        for o in super::traits::outcomes(effects) {
            let Some(p) = g.players.get_mut(&eid) else { return };
            match o {
                Outcome::Give(l, chance) => {
                    let dim = p.dimension;
                    if g.world_for_mut(dim).rand_f32() < chance {
                        l.into_iter().for_each(|e| self.give_effect(g, eid, e));
                    }
                }
                Outcome::Remove(l) => {
                    for d in l.iter().filter_map(|n| atomic_data::status_effect_by_name(n)) {
                        p.vitals.effects.remove(d.id);
                    }
                }
                Outcome::Clear => {
                    let ids: Vec<u8> = p.vitals.effects.list.iter().map(|e| e.effect_id).collect();
                    for id in ids {
                        p.vitals.effects.remove(id);
                    }
                }
                Outcome::Teleport(d) => self.teleport_randomly(g, eid, d),
                Outcome::Sound(s) => {
                    let (dim, at) = (p.dimension, (p.x.floor() + 0.5, p.y.floor() + 0.5, p.z.floor() + 0.5));
                    g.play_sound(dim, at, &s, 7, 1.0, 1.0, None, self.compression);
                }
            }
        }
    }

    /// `TeleportRandomlyConsumeEffect` through `LivingEntity.randomTeleport`.
    fn teleport_randomly(&self, g: &mut TenantInner, eid: i32, diameter: f64) {
        let Some(p) = g.players.get(&eid) else { return };
        let (dim, x, y, z) = (p.dimension, p.x, p.y, p.z);
        let comp = self.compression;
        for _ in 0..16 {
            let w = g.world_for_mut(dim);
            let tx = x + (w.rand_f64() - 0.5) * diameter;
            let ty = (y + (w.rand_f64() - 0.5) * diameter).clamp(dim.min_y() as f64, dim.max_y() as f64);
            let tz = z + (w.rand_f64() - 0.5) * diameter;
            let mut by = ty.floor() as i32;
            let (bx, bz) = (tx.floor() as i32, tz.floor() as i32);
            let mut ground = false;
            while by > dim.min_y() {
                if atomic_data::state_bits::blocks_motion(w.get_block(BlockPos::new(bx, by - 1, bz))) {
                    ground = true;
                    break;
                }
                by -= 1;
            }
            let ny = ty - (ty.floor() - by as f64);
            let bb = atomic_world::physics::Aabb::of_entity(tx, ny, tz, 0.6, 1.8);
            let clear = atomic_world::physics::block_collisions(w, &bb).iter().all(|b| !b.intersects(&bb));
            let dry = [0, 1].iter().all(|&d| atomic_world::fluids::Fluid::of(w.get_block(BlockPos::new(bx, by + d, bz))).is_empty());
            if ground && clear && dry {
                let rot = g.players.get(&eid).map_or((0.0, 0.0), |p| (p.yaw, p.pitch));
                if !self.may_teleport(g, eid, dim, Spot::of([tx, ny, tz], rot), TeleportCause::ChorusFruit) {
                    return;
                }
                if let Some(p) = g.players.get_mut(&eid) {
                    p.vitals.fall_distance = 0.0;
                    p.moves.forget_impulse();
                    super::player_move::send_teleport(p, [tx, ny, tz], rot, 0, comp);
                }
                g.game_event(dim, Event::Teleport, [x, y, z], eid, 0);
                g.play_sound(dim, (x, y, z), "item.chorus_fruit.teleport", 7, 1.0, 1.0, None, comp);
                return;
            }
        }
        let _ = ordered_by_nearest;
    }
}
