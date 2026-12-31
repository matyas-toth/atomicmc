//! Using things on entities: `Player.interactOn`, `Mob.mobInteract` of every kind, item uses on
//! living entities (`interactLivingEntity`), shearing and taming.

use atomic_world::sculk::Event;
use super::container::one;
use super::drops::mob_who;
use super::menus;
use super::nbt::{Compound, Tag};
use crate::mob_ai::{MobExtra, VehicleKind, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::section::SectionInterner;
use atomic_world::{vdata, Dimension};

/// `InteractionResult`; with `Server` the server also swings the arm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum R {
    Pass,
    Consume,
    Success,
    Server,
    Fail,
}

impl R {
    fn consumes(self) -> bool {
        matches!(self, R::Consume | R::Success | R::Server)
    }
}

const DYES: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red",
    "black",
];

fn name(s: &ItemStack) -> &'static str {
    if s.is_empty() {
        "air"
    } else {
        item_name(s.item_id)
    }
}

fn dye(s: &ItemStack) -> Option<u8> {
    let c = name(s).strip_suffix("_dye")?;
    DYES.iter().position(|d| *d == c).map(|i| i as u8)
}

fn item(n: &str) -> ItemStack {
    atomic_data::item_id_by_name(n).map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, 1))
}

/// `Animal.isFood`
fn is_food(kind: &str, s: &ItemStack) -> bool {
    let kind = match kind {
        "mooshroom" => "cow",
        "donkey" | "mule" | "zombie_horse" | "skeleton_horse" => "horse",
        "trader_llama" => "llama",
        "tadpole" => "frog",
        k => k,
    };
    !s.is_empty() && vdata::tag("item", &format!("{kind}_food")).contains(&name(s))
}

/// Slot of [`WorldMob::equipment`] an item goes into on its own, if this kind of mob may wear it.
pub(crate) fn slot_for(kind: &str, s: &ItemStack) -> Option<usize> {
    let e = super::traits::equippable(s)?;
    e.kinds.as_ref().is_none_or(|l| l.iter().any(|k| k == kind)).then_some(e.slot)
}

fn nutrition(s: &ItemStack) -> f32 {
    super::traits::food(s).map_or(1.0, |f| f.nutrition as f32)
}

fn horse(kind: &str) -> bool {
    matches!(kind, "horse" | "donkey" | "mule" | "llama" | "trader_llama" | "skeleton_horse" | "zombie_horse" | "camel")
}

/// `AbstractHorse.getMaxTemper`
pub fn max_temper(kind: &str) -> i32 {
    if matches!(kind, "llama" | "trader_llama") {
        30
    } else {
        100
    }
}

/// `setJumping(false)`, `navigation.stop()`, `setTarget(null)`
fn stand_still(m: &mut WorldMob) {
    if let Some(a) = m.ai.as_mut() {
        a.jumping = false;
        a.nav.stop();
        a.target = None;
    }
}

/// Everything about one use of an item on a mob.
struct Use<'a> {
    g: &'a mut TenantInner,
    eid: i32,
    id: i32,
    hand: u8,
    /// The item in that hand.
    s: ItemStack,
    sneaking: bool,
}

impl Use<'_> {
    fn i(&self) -> usize {
        self.g.mobs.iter().position(|m| m.entity_id == self.id).unwrap_or(0)
    }
    fn m(&self) -> &WorldMob {
        &self.g.mobs[self.i()]
    }
    fn mm(&mut self) -> &mut WorldMob {
        let i = self.i();
        &mut self.g.mobs[i]
    }
    fn kind(&self) -> &'static str {
        self.m().def().name
    }
    fn dim(&self) -> Dimension {
        self.m().dimension
    }
    fn at(&self) -> (f64, f64, f64) {
        let m = self.m();
        (m.x, m.y, m.z)
    }
    fn rand(&mut self, n: u32) -> i32 {
        let d = self.dim();
        self.g.world_for_mut(d).rand_int(n) as i32
    }
    fn randf(&mut self) -> f32 {
        let d = self.dim();
        self.g.world_for_mut(d).rand_f32()
    }
    fn owned(&self) -> bool {
        self.m().owner_uuid.is_some() && self.m().owner_uuid == self.g.players.get(&self.eid).map(|p| p.uuid)
    }
    fn hurt(&self) -> bool {
        self.m().health < crate::mob::living::max_health(self.m())
    }
    fn heal(&mut self, n: f32) {
        let max = crate::mob::living::max_health(self.m());
        let m = self.mm();
        m.health = (m.health + n).min(max);
    }
}

impl TenantRuntime {
    /// Ask plugins about a click on an entity. Clients say both where they click and that they do; only armor stands
    /// care where.
    fn may_reach_entity(&self, g: &mut TenantInner, eid: i32, pkt: &InteractPacket, hand: u8) -> bool {
        if !crate::plugins::listens(g, atomic_plugin_api::EventKind::EntityUse, atomic_plugin_api::Phase::Before) {
            return true;
        }
        let (Some(p), Some(e)) = (g.players.get(&eid), g.entity_view(pkt.entity_id)) else { return true };
        let near = (p.x - e.pos.0).powi(2) + (p.y - e.pos.1).powi(2) + (p.z - e.pos.2).powi(2) < 100.0;
        if !near || p.dimension != e.dim || (pkt.action == 0) == (e.type_name == "armor_stand") {
            return true;
        }
        self.may_use_entity(g, eid, pkt.entity_id, hand)
    }

    /// `ServerboundInteractPacket` other than an attack: action 0 on the entity, 2 at a point of it.
    pub(crate) fn interact(&self, g: &mut TenantInner, eid: i32, pkt: &InteractPacket, interner: &SectionInterner) {
        let _ = interner;
        let hand = (pkt.hand & 1) as u8;
        if !self.may_reach_entity(g, eid, pkt, hand) {
            return;
        }
        let Some(p) = g.players.get_mut(&eid) else { return };
        p.vitals.is_sneaking = pkt.sneaking;
        let (dim, mode) = (p.dimension, p.gamemode);
        let eye = [p.x, p.y + super::player_move::dims(p).2, p.z];
        let reach = super::living::player_attribute(p, "entity_interaction_range") + 3.0;
        let near = |b: &atomic_world::physics::Aabb| {
            let d = |k: usize| (b.min[k] - eye[k]).max(eye[k] - b.max[k]).max(0.0);
            d(0).powi(2) + d(1).powi(2) + d(2).powi(2) < reach * reach
        };
        let s = self.hand_item(g, eid, hand);
        let r = if let Some(v) = g.vehicles.iter().find(|v| v.entity_id == pkt.entity_id && v.dimension == dim) {
            let d = atomic_data::entity_def(v.entity_type_id).map_or((1.0, 1.0), |d| (d.width as f64, d.height as f64));
            if !near(&atomic_world::physics::Aabb::of_entity(v.x, v.y, v.z, d.0, d.1)) || pkt.action != 0 {
                return;
            }
            if mode == 3 && v.container.is_none() {
                return;
            }
            self.use_vehicle(g, eid, pkt.entity_id, hand, pkt.sneaking)
        } else if let Some(m) = g.mobs.iter().find(|m| m.entity_id == pkt.entity_id && m.dimension == dim && m.health > 0.0) {
            if !near(&super::dispenser::mob_box(m)) || mode == 3 {
                return;
            }
            if m.def().name == "armor_stand" && pkt.action == 2 {
                let at = pkt.target.map_or(0.0, |t| t[1] as f64);
                self.use_armor_stand(g, eid, pkt.entity_id, hand, at)
            } else if pkt.action != 0 {
                return;
            } else {
                let before = g.subject(pkt.entity_id);
                let mut u = Use { g: &mut *g, eid, id: pkt.entity_id, hand, s, sneaking: pkt.sneaking };
                let r = self.use_on_mob(&mut u);
                if r.consumes() {
                    if let Some(e) = u.g.subject(u.id).or(before) {
                        self.criterion_entity(u.g, eid, "player_interacted_with_entity", &e, &s);
                    }
                }
                if r.consumes() {
                    r
                } else {
                    let r = self.item_on_living(&mut u);
                    if r.consumes() {
                        u.g.entity_event(Event::EntityInteract, u.id, eid);
                    }
                    r
                }
            }
        } else if let Some(e) = g.generic_entities.iter().find(|e| e.entity_id == pkt.entity_id && e.dimension == dim) {
            let t = &super::entity_data::VANILLA_ENTITY_TYPES[e.entity_type_id as usize];
            let (w, h) = if t.name == "interaction" { (e.value("width"), e.value("height")) } else { (t.width as f64, t.height as f64) };
            if pkt.action != 0 || mode == 3 || !near(&atomic_world::physics::Aabb::of_entity(e.x, e.y, e.z, w, h)) {
                return;
            }
            self.use_thing(g, eid, pkt.entity_id, hand, pkt.sneaking)
        } else {
            return;
        };
        // Player.interactOn: creative players get back what was used up
        if r.consumes() && mode == 1 {
            let now = self.hand_item(g, eid, hand);
            if now.is_empty() && !s.is_empty() && s.count == 1 || now.can_stack_with(&s) && now.count < s.count {
                self.set_hand_item(g, eid, hand, s);
            }
        }
        if r == R::Server {
            self.swing(g, eid, hand, true);
        }
        if r.consumes() {
            g.survival_dirty = true;
        }
    }

    fn use_vehicle(&self, g: &mut TenantInner, eid: i32, id: i32, hand: u8, sneaking: bool) -> R {
        let Some(v) = g.vehicles.iter().find(|v| v.entity_id == id) else { return R::Pass };
        let kind = atomic_data::entity_def(v.entity_type_id).map_or("", |d| d.name);
        let boat = v.kind == VehicleKind::Boat;
        let storage = v.container.is_some();
        let r = self.use_with_lead(g, eid, id, hand, sneaking).unwrap_or_else(|| self.use_lead(g, eid, id, hand));
        if r != R::Pass {
            return r;
        }
        // AbstractChestBoat.interact: a seat first, the chest when sneaking or taken
        if boat && !sneaking && self.start_riding(g, eid, id, false) {
            return R::Success;
        }
        if kind == "furnace_minecart" {
            let held = self.hand_item(g, eid, hand);
            let Some(p) = g.players.get(&eid).map(|p| [p.x, p.z]) else { return R::Pass };
            let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) else { return R::Pass };
            let fuel = vdata::tag("item", "furnace_minecart_fuel").contains(&name(&held)) && v.phys.fuel + 3600 <= 32000;
            if fuel {
                v.phys.fuel += 3600;
            }
            if v.phys.fuel > 0 {
                (v.phys.push, v.phys.push_y) = ([v.x - p[0], v.z - p[1]], 0.0);
            }
            if fuel {
                self.consume_hand(g, eid, hand);
            }
            return R::Success;
        }
        if storage {
            let title = g.entity_view(id).map_or(Text::lit(""), |v| v.display_name());
            self.open_menu(g, eid, menus::Kind::Storage(vec![menus::Store::Vehicle(id)]), &title);
            if kind != "hopper_minecart" {
                self.anger_piglins(g, eid, false);
            }
            return R::Success;
        }
        if !boat && kind == "minecart" && !sneaking && self.start_riding(g, eid, id, false) {
            return R::Consume;
        }
        R::Pass
    }

    // -----------------------------------------------------------------------------------------
    // Shared parts
    // -----------------------------------------------------------------------------------------

    /// `Mob.interact`
    fn use_on_mob(&self, u: &mut Use) -> R {
        // checkAndHandleImportantInteractions
        if name(&u.s) == "name_tag" {
            let r = self.item_on_living(u);
            if r.consumes() {
                u.g.entity_event(Event::EntityInteract, u.id, u.eid);
                return r;
            }
        }
        if let Some(k) = name(&u.s).strip_suffix("_spawn_egg") {
            if k == u.kind() && self.offspring_from_egg(u) {
                u.g.entity_event(Event::EntityInteract, u.id, u.eid);
                return R::Server;
            }
            if k == u.kind() {
                return R::Pass;
            }
        }
        if let Some(r) = self.use_with_lead(u.g, u.eid, u.id, u.hand, u.sneaking) {
            return r;
        }
        // Entity.interact: taking off saddles, armor and carpets
        if name(&u.s) == "shears" && !u.sneaking && self.can_shear_equipment(u) && self.shear_equipment(u) {
            return R::Success;
        }
        let r = self.use_lead(u.g, u.eid, u.id, u.hand);
        if r != R::Pass {
            return r;
        }
        if u.kind() == "armor_stand" {
            return R::Pass;
        }
        let r = self.mob_interact(u);
        if r.consumes() && u.g.mobs.iter().any(|m| m.entity_id == u.id) && u.kind() == "hoglin" {
            u.mm().ext_mut().persistence_required = true;
        }
        if r.consumes() {
            u.g.entity_event(Event::EntityInteract, u.id, u.eid);
        }
        r
    }

    fn use_up(&self, u: &mut Use) {
        self.consume_hand(u.g, u.eid, u.hand);
    }

    /// `ItemUtils.createFilledResult` into the hand.
    fn fill(&self, u: &mut Use, with: ItemStack) {
        self.fill_result(u.g, u.eid, u.hand, with);
    }

    fn wear_down(&self, u: &mut Use, n: u16) {
        self.hurt_hand(u.g, u.eid, u.hand, n);
    }

    fn mob_voice(&self, u: &Use, sound: &str, volume: f32, pitch: f32) {
        if u.m().ext.as_ref().is_some_and(|e| e.silent) {
            return;
        }
        let source = if u.m().is_hostile() { 5 } else { 6 };
        u.g.play_sound(u.dim(), u.at(), sound, source, volume, pitch, None, self.compression());
    }

    fn mob_event(&self, u: &Use, event: u8) {
        u.g.to_watchers(u.id, encode_entity_event(u.id, event, self.compression()));
    }

    /// `AgeableMob.ageUp`
    fn age_up(&self, u: &mut Use, seconds: i32, forced: bool) {
        let m = u.mm();
        let old = m.age;
        m.age = (old + seconds * 20).min(0);
        let gained = m.age - old;
        if forced {
            m.keep_mut().forced_age += gained;
        }
        if m.age == 0 {
            m.age = m.keep.as_ref().map_or(0, |k| k.forced_age);
        }
        m.is_baby = m.age < 0;
        if old < 0 && !m.is_baby {
            crate::mob::beasts::came_of_age(m);
        }
    }

    /// `Animal.setInLove`
    fn fall_in_love(&self, u: &mut Use) {
        let who = u.g.players.get(&u.eid).map(|p| p.uuid);
        u.mm().keep_mut().love_cause = who;
        u.mm().love_ticks = 600;
        let who = u.g.players.get(&u.eid).map(|p| p.uuid);
        u.mm().keep_mut().love_cause = who;
        self.mob_event(u, 18);
    }

    fn eating_sound(&self, u: &mut Use) {
        let kind = u.kind();
        let vary = 0.8 + u.randf() * 0.4;
        match kind {
            "cat" | "fox" | "armadillo" => self.mob_voice(u, &format!("entity.{kind}.eat"), 1.0, 1.0),
            "frog" => u.g.play_sound_of(u.id, u.dim(), u.at(), "entity.frog.eat", 6, 2.0, 1.0, self.compression()),
            "goat" | "sniffer" => u.g.play_sound_of(u.id, u.dim(), u.at(), &format!("entity.{kind}.eat"), 6, 1.0, vary, self.compression()),
            _ => {}
        }
    }

    /// `Animal.mobInteract`: feeding.
    fn feed(&self, u: &mut Use) -> R {
        let kind = u.kind();
        // HappyGhast.canFallInLove
        if kind == "happy_ghast" && !u.m().is_baby {
            return R::Pass;
        }
        if !is_food(kind, &u.s) {
            return R::Pass;
        }
        let m = u.m();
        let (age, love) = (m.age, m.love_ticks);
        let give = |rt: &Self, u: &mut Use| {
            if kind == "axolotl" && name(&u.s) == "tropical_fish_bucket" {
                rt.fill(u, item("water_bucket"));
            } else {
                rt.use_up(u);
            }
        };
        if age == 0 && !m.is_baby && love == 0 {
            give(self, u);
            self.fall_in_love(u);
            self.eating_sound(u);
            return R::Server;
        }
        if m.is_baby {
            give(self, u);
            self.age_up(u, (-age / 20) / 10, true);
            self.eating_sound(u);
            return R::Success;
        }
        R::Pass
    }

    fn offspring_from_egg(&self, u: &mut Use) -> bool {
        let m = u.m();
        let ageable = atomic_data::MobCategory::Creature == m.def().category
            || matches!(u.kind(), "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" | "piglin" | "zoglin" | "hoglin" | "villager" | "axolotl");
        if !ageable || matches!(u.kind(), "parrot" | "bat") {
            return false;
        }
        let mut b = WorldMob::new(self.alloc_entity_id(), uuid::Uuid::new_v4(), m.entity_type_id, m.dimension, m.x, m.y, m.z);
        (b.color, b.variant) = (m.color, m.variant);
        b.is_baby = true;
        if !m.is_hostile() || u.kind() == "hoglin" {
            b.age = -24000;
            crate::mob::beasts::came_of_age(&mut b);
        }
        if u.kind() == "fox" {
            if let Some(who) = u.g.players.get(&u.eid).map(|p| p.uuid) {
                crate::mob::foxes::befriend(&mut b, who);
            }
        }
        self.add_mob(u.g, b);
        self.use_up(u);
        true
    }

    /// `ItemStack.interactLivingEntity`
    fn item_on_living(&self, u: &mut Use) -> R {
        let kind = u.kind();
        if name(&u.s) == "name_tag" {
            let Some(n) = u.s.custom_name() else { return R::Pass };
            let x = u.mm().ext_mut();
            x.custom_name = Some(n);
            x.persistence_required = true;
            self.use_up(u);
            return R::Success;
        }
        if let (Some(c), "sheep") = (dye(&u.s), kind) {
            let m = u.m();
            if matches!(m.extra, MobExtra::Sheep { sheared: false }) && m.color != c {
                u.g.play_sound(u.dim(), u.at(), "item.dye.use", 7, 1.0, 1.0, Some(u.eid), self.compression());
                u.mm().color = c;
                self.use_up(u);
                return R::Success;
            }
            return R::Pass;
        }
        // Equippable.equipOnTarget: saddles and harnesses
        if super::traits::equippable(&u.s).is_some_and(|e| e.on_mobs) {
            return self.equip_on(u);
        }
        R::Pass
    }

    fn can_use_slot(&self, u: &Use, slot: usize) -> bool {
        let m = u.m();
        match (slot, u.kind()) {
            (7, k) if horse(k) => !m.is_baby && (m.tame() || k == "camel"),
            (7, "pig" | "strider") | (6, "happy_ghast") => !m.is_baby,
            _ => true,
        }
    }

    fn equip_on(&self, u: &mut Use) -> R {
        let Some(slot) = slot_for(u.kind(), &u.s) else { return R::Pass };
        if !self.can_use_slot(u, slot) || !u.m().worn(slot).is_empty() {
            return R::Pass;
        }
        let s = one(&u.s);
        self.dress(u, slot, s);
        u.mm().always_drop(slot);
        self.use_up(u);
        R::Success
    }

    /// `setBodyArmorItem`: it comes off again when the animal dies, which stays for good.
    fn armor(&self, u: &mut Use) {
        let s = one(&u.s);
        self.dress(u, 6, s);
        u.mm().always_drop(6);
        u.mm().ext_mut().persistence_required = true;
        self.use_up(u);
    }

    /// `setItemSlot` with the sound of putting it on.
    fn dress(&self, u: &mut Use, slot: usize, s: ItemStack) {
        u.mm().wear(slot, s);
        self.equip_sound(u.g, u.id, slot, &s);
    }

    /// `LivingEntity.onEquipItem`
    pub(crate) fn equip_sound(&self, g: &mut TenantInner, id: i32, slot: usize, s: &ItemStack) {
        let equip = super::traits::equippable(s).map(|e| e.sound);
        g.entity_event(if equip.is_some() { Event::Equip } else { Event::Unequip }, id, id);
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return };
        if m.ext.as_ref().is_some_and(|e| e.silent) || equip.is_none() {
            return;
        }
        // getEquipSound of the saddled ones
        let sound = match (slot, m.def().name) {
            (7, "camel") => "entity.camel.saddle",
            (7, "pig") => "entity.pig.saddle",
            (7, "strider") => "entity.strider.saddle",
            _ => equip.as_deref().unwrap_or_default(),
        };
        let source = if m.is_hostile() { 5 } else { 6 };
        g.play_sound(m.dimension, (m.x, m.y, m.z), sound, source, 1.0, 1.0, None, self.compression());
    }

    /// `Mob.canShearEquipment`
    fn can_shear_equipment(&self, u: &Use) -> bool {
        match u.kind() {
            "wolf" => u.owned(),
            _ => u.m().rider.is_none(),
        }
    }

    /// `Entity.attemptToShearEquipment`
    fn shear_equipment(&self, u: &mut Use) -> bool {
        for slot in 0..8 {
            let s = u.m().worn(slot);
            let Some(does) = super::traits::equippable(&s).filter(|e| e.shearable) else { continue };
            if let Some(e) = u.g.subject(u.id) {
                // Paper has already moved the item into the world by then, so there is none to look at.
                self.criterion_entity(u.g, u.eid, "player_sheared_equipment", &e, &ItemStack::EMPTY);
            }
            let creative = u.g.players.get(&u.eid).is_some_and(|p| p.gamemode == 1);
            if s.enchant_level_by_name("binding_curse") > 0 && !creative {
                continue;
            }
            self.wear_down(u, 1);
            u.mm().wear(slot, ItemStack::EMPTY);
            u.mm().always_drop(slot);
            u.mm().ext_mut().persistence_required = true;
            self.mob_voice(u, &does.shear_sound, 1.0, 1.0);
            let (at, o) = (u.at(), super::riding::seat_middle(u.m()));
            self.spawn_dropped_item_locked(u.g, u.dim(), s, at.0 + o[0], at.1 + o[1], at.2 + o[2]);
            return true;
        }
        false
    }

    // -----------------------------------------------------------------------------------------
    // Mob.mobInteract
    // -----------------------------------------------------------------------------------------

    fn mob_interact(&self, u: &mut Use) -> R {
        let kind = u.kind();
        let n = name(&u.s);
        match kind {
            "wolf" => self.use_wolf(u),
            "cat" => self.use_cat(u),
            "parrot" => self.use_parrot(u),
            "ocelot" => {
                let m = u.m();
                let near = u.g.players.get(&u.eid).is_some_and(|p| (p.x - m.x).powi(2) + (p.y - m.y).powi(2) + (p.z - m.z).powi(2) < 9.0);
                if m.keep.as_ref().is_some_and(|k| k.trusting) || !is_food(kind, &u.s) || !near {
                    return self.feed(u);
                }
                self.use_up(u);
                let ok = u.rand(3) == 0;
                if ok {
                    u.mm().keep_mut().trusting = true;
                }
                self.mob_event(u, if ok { 41 } else { 40 });
                R::Success
            }
            "horse" | "donkey" | "mule" | "llama" | "trader_llama" | "skeleton_horse" | "zombie_horse" | "camel" => self.use_horse(u),
            "pig" | "strider" => {
                let food = is_food(kind, &u.s);
                if !food && u.m().saddled() && u.m().rider.is_none() && !u.sneaking {
                    self.start_riding(u.g, u.eid, u.id, false);
                    return R::Success;
                }
                let r = self.feed(u);
                if !r.consumes() {
                    return if slot_for(kind, &u.s) == Some(7) { self.equip_on(u) } else { R::Pass };
                }
                if kind == "strider" && food {
                    let p = 1.0 + (u.randf() - u.randf()) * 0.2;
                    self.mob_voice(u, "entity.strider.eat", 1.0, p);
                }
                r
            }
            "cow" | "goat" if n == "bucket" && !u.m().is_baby => {
                let loud = if crate::mob::beasts::screams(u.m()) { "screaming." } else { "" };
                self.player_sound(u.g, u.eid, &format!("entity.{kind}.{loud}milk"), 7, 1.0, 1.0, true);
                self.fill(u, item("milk_bucket"));
                R::Success
            }
            "goat" | "sniffer" => {
                let r = self.feed(u);
                // Goat and Sniffer.mobInteract add one to that of the animal
                if r.consumes() {
                    self.eating_sound(u);
                }
                r
            }
            "mooshroom" => self.use_mooshroom(u),
            "sheep" if n == "shears" => {
                if !self.can_shear(u.m()) {
                    return R::Consume;
                }
                self.shear(u.g, u.id, 7, u.s, Some(u.eid));
                self.wear_down(u, 1);
                R::Server
            }
            "snow_golem" | "bogged" if n == "shears" && self.can_shear(u.m()) => {
                self.shear(u.g, u.id, 7, u.s, Some(u.eid));
                self.wear_down(u, 1);
                R::Success
            }
            "iron_golem" => {
                if n != "iron_ingot" || !u.hurt() {
                    return R::Pass;
                }
                u.heal(25.0);
                let p = 1.0 + (u.randf() - u.randf()) * 0.2;
                self.mob_voice(u, "entity.iron_golem.repair", 1.0, p);
                self.use_up(u);
                R::Success
            }
            "armadillo" => {
                if n == "brush" && !u.m().is_baby {
                    self.brush_armadillo(u.g, u.id);
                    self.wear_down(u, 16);
                    return R::Success;
                }
                if crate::mob::beasts::scared(u.m()) {
                    return R::Fail;
                }
                self.feed(u)
            }
            "axolotl" | "cod" | "salmon" | "pufferfish" | "tropical_fish" | "tadpole" => {
                if kind == "tadpole" && is_food(kind, &u.s) {
                    // It grows by a tenth of what is left until it is a frog.
                    let left = 24000 - u.m().age;
                    self.use_up(u);
                    u.mm().age += (left / 20) / 10 * 20;
                    return R::Success;
                }
                if n == "water_bucket" {
                    return self.scoop_up(u);
                }
                self.feed(u)
            }
            "dolphin" => {
                if !vdata::tag("item", "fishes").contains(&n) {
                    return R::Pass;
                }
                self.mob_voice(u, "entity.dolphin.eat", 1.0, 1.0);
                self.use_up(u);
                if u.m().is_baby {
                    let left = -u.m().age;
                    self.age_up(u, (left / 20) / 10, true);
                } else {
                    u.mm().keep_mut().got_fish = true;
                }
                R::Success
            }
            "creeper" => {
                if !vdata::tag("item", "creeper_igniters").contains(&n) {
                    return R::Pass;
                }
                let snd = if n == "fire_charge" { "item.firecharge.use" } else { "item.flintandsteel.use" };
                let p = u.randf() * 0.4 + 0.8;
                u.g.play_sound(u.dim(), u.at(), snd, 5, 1.0, p, Some(u.eid), self.compression());
                crate::mob::special::light_creeper(u.mm());
                if u.s.max_damage() == 0 {
                    self.use_up(u);
                } else {
                    self.wear_down(u, 1);
                }
                R::Success
            }
            "zombie_villager" => {
                if n != "golden_apple" {
                    return R::Pass;
                }
                let weak = u.m().ext.as_ref().is_some_and(|e| e.effects.has(crate::combat::effect_id::WEAKNESS));
                if !weak {
                    return R::Consume;
                }
                self.use_up(u);
                let t = u.rand(2401) + 3600;
                let (by, level) = (u.g.players.get(&u.eid).map(|p| p.uuid), (u.g.difficulty(u.dim()) as i32 - 1).min(0));
                let m = u.mm();
                let k = m.keep_mut();
                (k.converting, k.converter) = (t, by);
                let fx = &mut m.ext_mut().effects;
                fx.remove(crate::combat::effect_id::WEAKNESS);
                fx.add(crate::combat::effect_id::STRENGTH, level.max(0) as u8, t);
                self.mob_event(u, 16);
                R::Server
            }
            "villager" | "wandering_trader" => self.use_villager(u.g, u.eid, u.id, u.hand),
            "allay" => {
                let has = u.m().worn(0);
                let dances = crate::mob::beasts::state(u.m()).is_some_and(|s| s.dancing);
                let rested = !u.m().keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("DuplicationCooldown")).and_then(Tag::as_f64).is_some_and(|v| v > 0.0);
                if dances && rested && vdata::tag("item", "duplicates_allays").contains(&n) {
                    let m = u.m();
                    let mut b = WorldMob::new(self.alloc_entity_id(), uuid::Uuid::new_v4(), m.entity_type_id, m.dimension, m.x, m.y, m.z);
                    b.ext_mut().persistence_required = true;
                    for m in [&mut b, u.mm()] {
                        m.keep_mut().nbt.get_or_insert_with(Default::default).put("DuplicationCooldown", Tag::Long(6000));
                    }
                    self.add_mob(u.g, b);
                    self.mob_event(u, 18);
                    u.g.play_sound(u.dim(), u.at(), "block.amethyst_block.chime", 6, 2.0, 1.0, Some(u.eid), self.compression());
                    self.use_up(u);
                    return R::Success;
                }
                if has.is_empty() && !u.s.is_empty() {
                    let s = one(&u.s);
                    let who = u.g.players.get(&u.eid).map(|p| p.uuid);
                    u.mm().wear(0, s);
                    u.mm().owner_uuid = who;
                    self.use_up(u);
                    u.g.play_sound(u.dim(), u.at(), "entity.allay.item_given", 6, 2.0, 1.0, Some(u.eid), self.compression());
                    return R::Success;
                }
                if !has.is_empty() && u.hand == 0 && u.s.is_empty() {
                    u.mm().wear(0, ItemStack::EMPTY);
                    u.mm().owner_uuid = None;
                    u.g.play_sound(u.dim(), u.at(), "entity.allay.item_taken", 6, 2.0, 1.0, Some(u.eid), self.compression());
                    // The allay waves it goodbye.
                    let wave = atomic_protocol::types::build_packet(atomic_protocol::ids::play_cb::ANIMATE, self.compression(), |w| {
                        w.write_varint(u.id);
                        w.write_u8(0);
                    });
                    u.g.to_watchers(u.id, wave);
                    let bag = crate::mob::beasts::empty_bag(u.mm());
                    if !bag.is_empty() {
                        let (at, eye) = (u.at(), crate::mob::dims(u.m()).2);
                        self.spawn_dropped_item_locked(u.g, u.dim(), bag, at.0, at.1 + eye - 0.3f32 as f64, at.2);
                        if let Some(i) = u.g.dropped_items.last_mut() {
                            // BehaviorUtils.throwItem to where it is itself
                            (i.vx, i.vy, i.vz) = (0.0, 0.0, 0.0);
                        }
                    }
                    let left = u.g.players.get_mut(&u.eid).map_or(0, |p| p.inventory.add_stack(has));
                    let _ = left;
                    return R::Success;
                }
                R::Pass
            }
            "panda" => {
                use crate::mob::pandas;
                let p = pandas::state(u.m()).unwrap_or_default();
                let scared = u.g.thundering(u.dim()) && pandas::variant(u.m()) == "worried";
                if scared {
                    return R::Pass;
                }
                if p.flags & pandas::LIES != 0 {
                    pandas::turns_over(u.mm());
                    return R::Success;
                }
                if !is_food(kind, &u.s) {
                    return R::Pass;
                }
                if u.m().ai.as_ref().is_some_and(|a| a.target.is_some()) {
                    pandas::comforts(u.mm());
                }
                if u.m().is_baby {
                    let left = -u.m().age;
                    self.use_up(u);
                    self.age_up(u, (left / 20) / 10, true);
                } else if u.m().age == 0 && u.m().love_ticks <= 0 {
                    self.use_up(u);
                    self.fall_in_love(u);
                } else {
                    if p.flags & pandas::SITS != 0 || u.m().ai.as_ref().is_some_and(|a| a.in_water) {
                        return R::Pass;
                    }
                    let s = one(&u.s);
                    let old = u.m().worn(0);
                    let at = u.at();
                    let creative = u.g.players.get(&u.eid).is_some_and(|p| p.gamemode == 1);
                    if !old.is_empty() && !creative {
                        self.spawn_dropped_item_locked(u.g, u.dim(), old, at.0, at.1, at.2);
                    }
                    pandas::takes_food(u.mm(), s);
                    self.use_up(u);
                }
                R::Server
            }
            "piglin" => {
                let s = one(&u.s);
                if !self.offer_gold(u.g, u.id, s) {
                    return R::Pass;
                }
                self.use_up(u);
                R::Success
            }
            "happy_ghast" => {
                if u.m().is_baby {
                    return self.feed(u);
                }
                let r = self.item_on_living(u);
                if r.consumes() {
                    return r;
                }
                if !u.m().worn(6).is_empty() && !u.sneaking {
                    self.start_riding(u.g, u.eid, u.id, false);
                    return R::Success;
                }
                self.feed(u)
            }
            _ => self.feed(u),
        }
    }

    /// `TamableAnimal.tame`
    fn tame(&self, u: &mut Use) {
        let who = u.g.players.get(&u.eid).map(|p| p.uuid);
        let eid = u.eid;
        let m = u.mm();
        m.extra = MobExtra::Tamed { owner_eid: eid };
        m.owner_uuid = who;
        if m.def().name == "wolf" {
            // Wolf.applyTamingSideEffects
            let x = m.ext_mut();
            super::attributes::get_mut(&mut x.attributes, super::attributes::attr::MAX_HEALTH).base = Some(40.0);
            m.health = 40.0;
        }
        if let Some(e) = u.g.subject(u.id) {
            self.criterion_entity(u.g, eid, "tame_animal", &e, &ItemStack::EMPTY);
        }
    }

    fn use_wolf(&self, u: &mut Use) -> R {
        let n = name(&u.s);
        if !u.m().tame() {
            if n == "bone" && u.m().anger_ticks == 0 {
                self.use_up(u);
                if u.rand(3) == 0 {
                    self.tame(u);
                    u.mm().sitting = true;
                    stand_still(u.mm());
                    self.mob_event(u, 7);
                } else {
                    self.mob_event(u, 6);
                }
                return R::Server;
            }
            return self.feed(u);
        }
        if is_food("wolf", &u.s) && u.hurt() {
            let n = 2.0 * nutrition(&u.s);
            self.use_up(u);
            u.heal(n);
            return R::Success;
        }
        if let (Some(c), true) = (dye(&u.s), u.owned()) {
            if c != u.m().color {
                u.mm().color = c;
                self.use_up(u);
                return R::Success;
            }
            return self.feed(u);
        }
        let own = u.owned();
        if n == "wolf_armor" && u.m().worn(6).is_empty() && own && !u.m().is_baby {
            self.armor(u);
            return R::Success;
        }
        let armor = u.m().worn(6);
        if u.m().sitting && !armor.is_empty() && own && armor.damage > 0 && n == "armadillo_scute" {
            self.use_up(u);
            self.mob_voice(u, "item.wolf_armor.repair", 1.0, 1.0);
            let mut a = armor;
            a.damage = a.damage.saturating_sub((a.max_damage() as f32 * 0.125) as u16);
            u.mm().wear(6, a);
            return R::Success;
        }
        let r = self.feed(u);
        if !r.consumes() && own {
            let m = u.mm();
            m.sitting = !m.sitting;
            stand_still(m);
            return R::Success;
        }
        r
    }

    fn use_cat(&self, u: &mut Use) -> R {
        if u.m().tame() {
            if !u.owned() {
                return self.feed(u);
            }
            if let Some(c) = dye(&u.s) {
                if c != u.m().color {
                    u.mm().color = c;
                    u.mm().ext_mut().persistence_required = true;
                    self.use_up(u);
                    return R::Success;
                }
            } else if is_food("cat", &u.s) && u.hurt() {
                let n = nutrition(&u.s);
                self.use_up(u);
                u.heal(n);
                self.eating_sound(u);
                return R::Success;
            }
            let r = self.feed(u);
            if !r.consumes() {
                let m = u.mm();
                m.sitting = !m.sitting;
                return R::Success;
            }
            return r;
        }
        if is_food("cat", &u.s) {
            self.use_up(u);
            if u.rand(3) == 0 {
                self.tame(u);
                u.mm().sitting = true;
                self.mob_event(u, 7);
            } else {
                self.mob_event(u, 6);
            }
            u.mm().ext_mut().persistence_required = true;
            self.eating_sound(u);
            return R::Success;
        }
        let r = self.feed(u);
        if r.consumes() {
            u.mm().ext_mut().persistence_required = true;
        }
        r
    }

    fn use_parrot(&self, u: &mut Use) -> R {
        let n = name(&u.s);
        if !u.m().tame() && vdata::tag("item", "parrot_food").contains(&n) {
            self.use_up(u);
            let p = 1.0 + (u.randf() - u.randf()) * 0.2;
            self.mob_voice(u, "entity.parrot.eat", 1.0, p);
            if u.rand(10) == 0 {
                self.tame(u);
                self.mob_event(u, 7);
            } else {
                self.mob_event(u, 6);
            }
            return R::Success;
        }
        if vdata::tag("item", "parrot_poisonous_food").contains(&n) {
            self.use_up(u);
            u.mm().ext_mut().effects.add(crate::combat::effect_id::POISON, 0, 900);
            let from = super::player_hurt::Blame::of(u.g, Some(u.eid));
            let i = u.i();
            let r = self.hurt_mob_at(u.g, i, f32::MAX, super::living::damage_id("player_attack"), &from);
            if r.died {
                let now = u.g.meta.world_age as u64;
                self.kill_mob_locked(u.g, i, Some(u.eid), now);
            }
            return R::Success;
        }
        let grounded = u.m().ai.as_ref().is_none_or(|a| a.on_ground);
        if grounded && u.m().tame() && u.owned() {
            let m = u.mm();
            m.sitting = !m.sitting;
            return R::Success;
        }
        R::Pass
    }

    /// `Bucketable.bucketMobPickup`
    fn scoop_up(&self, u: &mut Use) -> R {
        let kind = u.kind();
        let mut b = item(&format!("{kind}_bucket"));
        if let Some(n) = u.m().custom_name() {
            b.set_custom_name(Some(n.to_string()));
        }
        // saveToBucketTag
        let m = u.m();
        let mut c = Compound::new();
        use super::nbt::Tag;
        if let Some(e) = &m.ext {
            for (k, v) in [("NoAI", e.no_ai), ("Silent", e.silent), ("NoGravity", e.no_gravity), ("Glowing", e.glowing), ("Invulnerable", e.invulnerable)] {
                if v {
                    c.put(k, Tag::Byte(1));
                }
            }
        }
        c.put("Health", Tag::Float(m.health));
        if kind == "axolotl" || kind == "tadpole" {
            c.put("Age", Tag::Int(m.age));
            if kind == "tadpole" {
                c.put("AgeLocked", Tag::Byte(0));
            }
        }
        for (k, v) in super::components::bucketed(kind, m.variant) {
            b.set_component(k, &format!("\"{v}\""));
        }
        b.set_component("bucket_entity_data", &super::nbt::to_snbt(&Tag::Compound(c)));
        let sound = match kind {
            "axolotl" => "item.bucket.fill_axolotl",
            "tadpole" => "item.bucket.fill_tadpole",
            _ => "item.bucket.fill_fish",
        };
        self.mob_voice(u, sound, 1.0, 1.0);
        self.criterion_item(u.g, u.eid, "filled_bucket", &b);
        self.fill(u, b);
        let i = u.i();
        u.g.mobs.remove(i);
        R::Success
    }

    fn use_mooshroom(&self, u: &mut Use) -> R {
        let n = name(&u.s);
        if n == "bowl" && !u.m().is_baby {
            let stew = std::mem::take(&mut u.mm().keep_mut().stew);
            let (out, snd) = if stew.is_empty() {
                (item("mushroom_stew"), "entity.mooshroom.milk")
            } else {
                let mut s = item("suspicious_stew");
                s.modify_extra(|e| e.stew_effects = stew);
                (s, "entity.mooshroom.suspicious_milk")
            };
            self.fill(u, out);
            self.mob_voice(u, snd, 1.0, 1.0);
            return R::Success;
        }
        if n == "shears" && self.can_shear(u.m()) {
            self.shear(u.g, u.id, 7, u.s, Some(u.eid));
            self.wear_down(u, 1);
            return R::Success;
        }
        if u.m().variant == 1 {
            if let Some(fx) = flower_effects(n) {
                if u.m().keep.as_ref().is_none_or(|k| k.stew.is_empty()) {
                    self.use_up(u);
                    u.mm().keep_mut().stew = fx;
                    self.mob_voice(u, "entity.mooshroom.eat", 2.0, 1.0);
                }
                return R::Success;
            }
        }
        if n == "bucket" && !u.m().is_baby {
            self.player_sound(u.g, u.eid, "entity.cow.milk", 7, 1.0, 1.0, true);
            self.fill(u, item("milk_bucket"));
            return R::Success;
        }
        self.feed(u)
    }

    // -----------------------------------------------------------------------------------------
    // Horses
    // -----------------------------------------------------------------------------------------

    fn use_horse(&self, u: &mut Use) -> R {
        let kind = u.kind();
        let m = u.m();
        let (baby, tame, ridden) = (m.is_baby, m.tame(), m.rider.is_some());
        if matches!(kind, "skeleton_horse" | "zombie_horse") && !tame {
            return R::Pass;
        }
        if kind == "camel" {
            if u.sneaking && !baby {
                self.open_horse(u);
                return R::Success;
            }
            let r = self.item_on_living(u);
            if r.consumes() {
                return r;
            }
            if is_food(kind, &u.s) {
                return self.feed_horse(u);
            }
            if u.g.riding.passengers(u.id).len() < 2 && !baby {
                self.start_riding(u.g, u.eid, u.id, false);
            }
            return R::Success;
        }
        let menu = !baby && tame && u.sneaking;
        if !ridden && !menu && !u.s.is_empty() && !matches!(kind, "skeleton_horse" | "zombie_horse") {
            if is_food(kind, &u.s) {
                return self.feed_horse(u);
            }
            if !tame {
                self.make_mad(u);
                return R::Success;
            }
            let chested = matches!(kind, "donkey" | "mule" | "llama" | "trader_llama");
            if chested && name(&u.s) == "chest" && !u.m().keep.as_ref().is_some_and(|k| k.chest) {
                let size = if kind.contains("llama") { u.m().strength() as usize * 3 } else { 15 };
                let k = u.mm().keep_mut();
                k.chest = true;
                k.items = vec![ItemStack::EMPTY; size];
                let p = (u.randf() - u.randf()) * 0.2 + 1.0;
                self.mob_voice(u, if kind.contains("llama") { "entity.llama.chest" } else { "entity.donkey.chest" }, 1.0, p);
                self.use_up(u);
                return R::Success;
            }
        }
        // AbstractHorse.mobInteract
        if ridden || baby {
            return self.feed(u);
        }
        if tame && u.sneaking {
            self.open_horse(u);
            return R::Success;
        }
        if !u.s.is_empty() {
            let r = self.item_on_living(u);
            if r.consumes() {
                return r;
            }
            if slot_for(kind, &u.s) == Some(6) && u.m().worn(6).is_empty() {
                self.armor(u);
                return R::Success;
            }
        }
        if let Some(p) = u.g.players.get_mut(&u.eid) {
            let m = u.g.mobs.iter().find(|m| m.entity_id == u.id);
            (p.yaw, p.pitch) = (m.map_or(p.yaw, |m| m.yaw), 0.0);
        }
        self.start_riding(u.g, u.eid, u.id, false);
        R::Success
    }

    /// `AbstractHorse.fedFood` and the `handleEating` of horses, llamas and camels.
    fn feed_horse(&self, u: &mut Use) -> R {
        let kind = u.kind();
        let n = name(&u.s);
        let m = u.m();
        let (tame, grown, idle) = (m.tame(), m.age == 0 && !m.is_baby, m.love_ticks == 0);
        // health, seconds of growth, temper, whether it breeds
        let (heal, grow, temper, breeds) = if kind == "camel" {
            (2.0, 10, 0, true)
        } else if kind.contains("llama") {
            match n {
                "wheat" => (2.0, 10, 3, false),
                "hay_block" => (10.0, 90, 6, true),
                _ => return R::Pass,
            }
        } else {
            match n {
                "wheat" => (2.0, 20, 3, false),
                "sugar" => (1.0, 30, 3, false),
                "hay_block" => (20.0, 180, 0, false),
                "apple" | "carrot" => (3.0, 60, 3, false),
                "golden_carrot" => (4.0, 60, 5, true),
                "golden_apple" | "enchanted_golden_apple" => (10.0, 240, 10, true),
                _ => (0.0, 0, 0, false),
            }
        };
        let mut ate = false;
        if breeds && (tame || kind == "camel") && grown && idle {
            self.fall_in_love(u);
            ate = true;
        }
        if u.hurt() && heal > 0.0 {
            u.heal(heal);
            ate = true;
        }
        if u.m().is_baby && grow > 0 {
            self.age_up(u, grow, false);
            ate = true;
        }
        let had = u.m().keep.as_ref().map_or(0, |k| k.temper);
        if temper > 0 && (ate || !tame) && had < max_temper(kind) {
            u.mm().keep_mut().temper = (had + temper).min(max_temper(kind));
            ate = true;
        }
        if !ate {
            return R::Pass;
        }
        // openMouth, which llamas do without
        if !kind.contains("llama") {
            u.mm().keep_mut().mouth = 1;
        }
        let sound = match kind {
            "horse" => Some("entity.horse.eat"),
            "donkey" => Some("entity.donkey.eat"),
            "mule" => Some("entity.mule.eat"),
            "llama" | "trader_llama" => Some("entity.llama.eat"),
            "camel" => Some("entity.camel.eat"),
            _ => None,
        };
        if let Some(s) = sound {
            let p = 1.0 + (u.randf() - u.randf()) * 0.2;
            self.mob_voice(u, s, 1.0, p);
        }
        self.use_up(u);
        R::Server
    }

    /// `AbstractHorse.makeMad`
    fn make_mad(&self, u: &mut Use) {
        let kind = u.kind();
        if u.m().keep.as_ref().is_some_and(|k| k.rears > 0) {
            return;
        }
        if matches!(kind, "horse" | "donkey" | "mule") {
            u.mm().keep_mut().rears = 20;
        }
        self.horse_angry(u.g, u.id, kind);
    }

    pub(crate) fn horse_angry(&self, g: &TenantInner, id: i32, kind: &str) {
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return };
        if m.ext.as_ref().is_some_and(|e| e.silent) || matches!(kind, "camel" | "skeleton_horse" | "zombie_horse") {
            return;
        }
        let k = if kind == "trader_llama" { "llama" } else { kind };
        g.play_sound(m.dimension, (m.x, m.y, m.z), &format!("entity.{k}.angry"), 6, 0.8, 1.0, None, self.compression());
    }

    /// `RunAroundLikeCrazyGoal.tick`: every now and then an untamed horse decides about its rider.
    pub(crate) fn try_horse(&self, g: &mut TenantInner, id: i32) {
        let Some(rider) = g.riding.passengers(id).first().copied() else { return };
        let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) else { return };
        let (kind, dim) = (g.mobs[i].def().name, g.mobs[i].dimension);
        if let Some(who) = g.players.get(&rider).map(|p| p.uuid) {
            let max = max_temper(kind);
            let temper = g.mobs[i].keep.as_ref().map_or(0, |k| k.temper);
            if (g.world_for_mut(dim).rand_int(max as u32) as i32) < temper {
                let m = &mut g.mobs[i];
                m.owner_uuid = Some(who);
                m.extra = MobExtra::Tamed { owner_eid: rider };
                g.to_watchers(id, encode_entity_event(id, 7, self.compression()));
                if let Some(e) = g.subject(id) {
                    self.criterion_entity(g, rider, "tame_animal", &e, &ItemStack::EMPTY);
                }
                return;
            }
            g.mobs[i].keep_mut().temper = (temper + 5).min(max);
        }
        self.eject_passengers(g, id);
        self.horse_angry(g, id, kind);
        g.to_watchers(id, encode_entity_event(id, 6, self.compression()));
    }

    fn open_horse(&self, u: &mut Use) {
        let m = u.m();
        let aboard = u.g.riding.passengers(u.id).contains(&u.eid);
        if (m.rider.is_none() || aboard) && (m.tame() || u.kind() == "camel") {
            self.open_menu(u.g, u.eid, menus::Kind::Horse(u.id), &Text::lit(""));
        }
    }

    // -----------------------------------------------------------------------------------------
    // Shearing
    // -----------------------------------------------------------------------------------------

    /// `Shearable.readyForShearing`
    pub(crate) fn can_shear(&self, m: &WorldMob) -> bool {
        let sheared = m.keep.as_ref().is_some_and(|k| k.sheared);
        match m.def().name {
            "sheep" => !m.is_baby && matches!(m.extra, MobExtra::Sheep { sheared: false }),
            "mooshroom" => !m.is_baby,
            "snow_golem" | "bogged" => !sheared,
            _ => false,
        }
    }

    /// `Shearable.shear`; `source` is the category of its sound.
    pub(crate) fn shear(&self, g: &mut TenantInner, id: i32, source: i32, tool: ItemStack, by: Option<i32>) {
        let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) else { return };
        let m = &g.mobs[i];
        let kind = m.def().name;
        let (dim, at) = (m.dimension, (m.x, m.y, m.z));
        let (_, h, eye) = crate::mob::dims(m);
        let pos = BlockPos::new(at.0.floor() as i32, at.1.floor() as i32, at.2.floor() as i32);
        let drops = self.roll_at(g, &format!("shearing/{kind}"), dim, pos, mob_who(m), tool);
        g.play_sound_of(id, dim, at, &format!("entity.{kind}.shear"), source, 1.0, 1.0, self.compression());
        if source == 7 {
            // Dispensers have it at the block.
            g.entity_event(Event::Shear, id, by.unwrap_or(-1));
        }
        match kind {
            "sheep" => g.mobs[i].extra = MobExtra::Sheep { sheared: true },
            "mooshroom" => {
                self.convert_mob(g, i, "cow");
                self.send_particles(g, dim, "explosion", [at.0, at.1 + h * 0.5, at.2], 1, [0.0; 3], 0.0);
            }
            _ => g.mobs[i].keep_mut().sheared = true,
        }
        let up = match kind {
            "sheep" => 1.0,
            "snow_golem" => eye,
            _ => h,
        };
        for d in drops {
            self.spawn_dropped_item_locked(g, dim, d, at.0, at.1 + up, at.2);
            if kind == "sheep" {
                let w = g.world_for_mut(dim);
                let mut r = || w.rand_f32() as f64;
                let push = [(r() - r()) * 0.1, r() * 0.05, (r() - r()) * 0.1];
                if let Some(e) = g.dropped_items.last_mut() {
                    (e.vx, e.vy, e.vz) = (e.vx + push[0], e.vy + push[1], e.vz + push[2]);
                }
            }
        }
        g.survival_dirty = true;
    }

    /// `Mob.convertTo`: another kind of mob in its place, with name, age and gear.
    pub(crate) fn convert_mob(&self, g: &mut TenantInner, i: usize, into: &str) -> Option<i32> {
        let kind = atomic_data::entity_id_by_name(into)?;
        let m = g.mobs.remove(i);
        let data = m.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("data")).cloned();
        let mut n = WorldMob::new(self.alloc_entity_id(), uuid::Uuid::new_v4(), kind, m.dimension, m.x, m.y, m.z);
        (n.yaw, n.age, n.is_baby, n.vx, n.vy, n.vz) = (m.yaw, m.age, m.is_baby, m.vx, m.vy, m.vz);
        if let Some(e) = &m.ext {
            let x = n.ext_mut();
            (x.custom_name, x.custom_name_visible) = (e.custom_name.clone(), e.custom_name_visible);
            (x.no_ai, x.persistence_required, x.silent) = (e.no_ai, e.persistence_required, e.silent);
            (x.invulnerable, x.no_gravity, x.tags) = (e.invulnerable, e.no_gravity, e.tags.clone());
        }
        if let Some(data) = data {
            n.keep_mut().nbt.get_or_insert_with(Default::default).put("data", data);
        }
        n.equipment = m.equipment.clone();
        Some(self.add_mob(g, n))
    }

    /// `Armadillo.brushOffScute`
    pub(crate) fn brush_armadillo(&self, g: &mut TenantInner, id: i32) {
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return };
        let (dim, at) = (m.dimension, (m.x, m.y, m.z));
        self.spawn_dropped_item_locked(g, dim, item("armadillo_scute"), at.0, at.1, at.2);
        g.play_sound(dim, at, "entity.armadillo.brush", 6, 1.0, 1.0, None, self.compression());
    }

    /// Timers of things players started: piglins looking at gold, villagers being cured.
    pub(crate) fn tick_kept(&self, g: &mut TenantInner, id: i32) {
        let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) else { return };
        let Some(k) = g.mobs[i].keep.as_mut() else { return };
        if k.mouth > 0 {
            k.mouth = if k.mouth >= 30 { 0 } else { k.mouth + 1 };
        }
        k.rears = k.rears.saturating_sub(1);
        if k.converting <= 0 {
            return;
        }
        // ZombieVillager.getConversionProgress: beds and bars nearby help
        let m = &g.mobs[i];
        let (dim, at) = (m.dimension, BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32));
        let mut step = 1;
        let w = g.world_for_mut(dim);
        if w.rand_f32() < 0.01 {
            let mut found = 0;
            'scan: for x in -4..4 {
                for y in -4..4 {
                    for z in -4..4 {
                        let n = atomic_data::block_def_for_state(w.get_block(BlockPos::new(at.x + x, at.y + y, at.z + z))).name;
                        if n == "iron_bars" || n.ends_with("_bed") {
                            if w.rand_f32() < 0.3 {
                                step += 1;
                            }
                            found += 1;
                            if found >= 14 {
                                break 'scan;
                            }
                        }
                    }
                }
            }
        }
        let k = g.mobs[i].keep_mut();
        k.converting -= step;
        if k.converting <= 0 {
            // finishConversion
            k.converting = 0;
            let who = k.converter.take();
            let kept = g.mobs[i].keep.clone();
            let baby = g.mobs[i].is_baby;
            if let Some(n) = self.convert_mob(g, i, "villager") {
                if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == n) {
                    m.keep = kept;
                    m.equipment = None;
                    if baby {
                        m.age = -24000;
                    }
                    if let Some(p) = who {
                        super::villager::cured(m, p);
                    }
                    let healer = who.and_then(|u| g.players.values().find(|p| p.uuid == u)).map(|p| p.entity_id);
                    if let Some(p) = healer {
                        self.criterion(g, p, "cured_zombie_villager", &|_, _, _| true);
                    }
                    let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == n) else { return };
                    let nausea = atomic_data::status_effect_by_name("nausea").map_or(9, |d| d.id);
                    m.ext_mut().effects.add(nausea, 0, 200);
                    let at = BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32);
                    g.level_event(dim, 1027, at, 0, false, self.compression());
                }
            }
        }
    }

}

/// `SuspiciousEffectHolder` of flowers
pub fn flower_effects(flower: &str) -> Option<Vec<(u8, i32)>> {
    crate::inventory::stew_effects(flower)
}
