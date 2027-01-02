//! Player use interactions: `ServerPlayerGameMode.useItemOn` / `useItem` for blocks and the
//! world-changing items (`BlockState.useItemOn`, `useWithoutItem`, `Item.useOn`, bucket and
//! boat raycasts).

use atomic_data::{block_class, is_instance, BlockClass as C};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::sculk::Event;
use atomic_world::behavior;
use atomic_world::blocks;
use atomic_world::bonemeal;
use atomic_world::fluids::{self, Fluid};
use atomic_world::overlay::{TenantWorld, WorldMutationEvents};
use atomic_world::physics::{self, Aabb, ClipFluid};
use atomic_world::placement::{self, PlaceCtx};
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{self as eng, rel, Cx, Dir, UPDATE_LIMIT};
use atomic_world::Dimension;

use super::nbt::{Compound, Tag};
use crate::tenant::{TenantInner, TenantRuntime, SOUND_BLOCKS};

/// `InteractionResult`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Pass,
    Fail,
    Consume,
    Success,
    /// `TRY_WITH_EMPTY_HAND`
    TryEmpty,
}

impl Use {
    pub fn consumes(self) -> bool {
        matches!(self, Use::Consume | Use::Success)
    }
}

/// One right click on a block.
#[derive(Debug, Clone, Copy)]
pub struct Click {
    pub eid: i32,
    pub hand: u8,
    pub dim: Dimension,
    pub pos: BlockPos,
    pub face: Dir,
    /// absolute hit location
    pub loc: [f64; 3],
    pub inside: bool,
}

fn prop(st: u16, name: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, name)
}

fn with(st: u16, name: &str, v: &str) -> u16 {
    atomic_data::block_state::with_property(st, name, v).unwrap_or(st)
}

fn flag(st: u16, name: &str) -> bool {
    prop(st, name) == Some("true")
}

fn setb(st: u16, name: &str, v: bool) -> u16 {
    with(st, name, if v { "true" } else { "false" })
}

fn int(st: u16, name: &str) -> i32 {
    prop(st, name).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn name_of(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn dflt(name: &str) -> u16 {
    atomic_data::default_state_by_name(name).unwrap_or(blocks::AIR)
}

fn item_name(s: &ItemStack) -> &'static str {
    if s.is_empty() {
        "air"
    } else {
        atomic_protocol::items::item_name(s.item_id)
    }
}

fn item(name: &str, n: u8) -> ItemStack {
    atomic_data::item_id_by_name(name).map_or(ItemStack::EMPTY, |id| ItemStack::new(id as i32, n))
}

pub(crate) fn item_tagged(s: &ItemStack, tag: &str) -> bool {
    let id = atomic_data::generated::tags::ITEM_TAG_NAMES.iter().find(|(n, _)| *n == tag).map(|t| t.1);
    !s.is_empty() && id.is_some_and(|t| atomic_data::item_has_tag(t, s.item_id.max(0) as u16))
}

fn dir_of(face: i32) -> Dir {
    Dir::ALL.get(face.clamp(0, 5) as usize).copied().unwrap_or(Dir::Up)
}

/// Copy the properties the two states share (`Block.withPropertiesOf`).
fn with_properties_of(target: u16, from: u16) -> u16 {
    atomic_data::block_state::state_properties(from).into_iter().fold(target, |s, (k, v)| with(s, k, v))
}

/// Items placed by `AxeItem` stripping.
fn stripped(name: &str) -> Option<String> {
    let strip = name.ends_with("_log") || name.ends_with("_wood") || name.ends_with("_stem") || name.ends_with("_hyphae") || name == "bamboo_block";
    let not = name.starts_with("stripped_") || matches!(name, "mushroom_stem" | "melon_stem" | "pumpkin_stem" | "attached_melon_stem" | "attached_pumpkin_stem" | "petrified_wood" | "big_dripleaf_stem");
    (strip && !not).then(|| format!("stripped_{name}"))
}

/// `NoteBlock.getPitchFromNote`.
fn note_pitch(note: i32) -> f32 {
    2f64.powf((note as f64 - 12.0) / 12.0) as f32
}

const NOTE_SOUNDS: [&str; 23] = [
    "block.note_block.harp",
    "block.note_block.basedrum",
    "block.note_block.snare",
    "block.note_block.hat",
    "block.note_block.bass",
    "block.note_block.flute",
    "block.note_block.bell",
    "block.note_block.guitar",
    "block.note_block.chime",
    "block.note_block.xylophone",
    "block.note_block.iron_xylophone",
    "block.note_block.cow_bell",
    "block.note_block.didgeridoo",
    "block.note_block.bit",
    "block.note_block.banjo",
    "block.note_block.pling",
    "block.note_block.imitate.zombie",
    "block.note_block.imitate.skeleton",
    "block.note_block.imitate.creeper",
    "block.note_block.imitate.ender_dragon",
    "block.note_block.imitate.wither_skeleton",
    "block.note_block.imitate.piglin",
    "ui.button.click",
];

impl TenantRuntime {
    /// Run a block-engine action and deliver its updates.
    pub(crate) fn world_act<R>(
        &self,
        g: &mut TenantInner,
        dim: Dimension,
        interner: &SectionInterner,
        f: impl FnOnce(&mut TenantWorld, &mut Cx) -> R,
    ) -> R {
        let now = g.meta.world_age.max(0) as u64;
        let mut events = WorldMutationEvents::default();
        let r = {
            let mut cx = Cx::new(interner, now, &mut events);
            f(g.world_for_mut(dim), &mut cx)
        };
        self.broadcast_world_events_locked(g, dim, events);
        r
    }

    /// `level.setBlock(pos, state, flags)`.
    pub(crate) fn set_state(&self, g: &mut TenantInner, dim: Dimension, interner: &SectionInterner, pos: BlockPos, st: u16, flags: u32) -> bool {
        self.world_act(g, dim, interner, |w, cx| eng::set_block(w, cx, pos, st, flags, UPDATE_LIMIT))
    }

    /// `DragonEggBlock.teleport`
    fn egg_escapes(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, interner: &SectionInterner) {
        self.world_act(g, dim, interner, |w, cx| {
            for _ in 0..1000 {
                let mut r = |n: u32| w.rand_int(n) as i32 - w.rand_int(n) as i32;
                let p = BlockPos::new(pos.x + r(16), pos.y + r(8), pos.z + r(16));
                if blocks::is_air(w.get_block(p)) {
                    eng::set_block(w, cx, p, st, 2, UPDATE_LIMIT);
                    eng::remove_block(w, cx, pos);
                    return;
                }
            }
        });
    }

    /// `BlockState.attack`: what starting to dig a block does.
    pub(crate) fn attack_block(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, st: u16, interner: &SectionInterner) {
        let Some(dim) = g.players.get(&eid).map(|p| p.dimension) else { return };
        match block_class(st) {
            C::NoteBlock => {
                self.play_note(g, dim, pos, eid, interner);
                self.award_custom(g, eid, "play_noteblock", 1);
            }
            C::RedStoneOreBlock if !flag(st, "lit") => {
                self.set_state(g, dim, interner, pos, setb(st, "lit", true), 3);
            }
            C::DragonEggBlock => self.egg_escapes(g, dim, pos, st, interner),
            _ => {}
        }
    }

    /// `ComposterBlock.extractProduce`
    pub(crate) fn empty_composter(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let w = g.world_for_mut(dim);
        let st = w.get_block(pos);
        let mut r = || (w.rand_f64() - 0.5) * 0.7;
        let (dx, dy, dz) = (r(), r(), r());
        self.spawn_dropped_item_locked(g, dim, item("bone_meal", 1), pos.x as f64 + 0.5 + dx, pos.y as f64 + 1.01 + dy, pos.z as f64 + 0.5 + dz);
        self.set_state(g, dim, interner, pos, with(st, "level", "0"), 3);
        self.block_sound(g, dim, pos, "block.composter.empty", 1.0, 1.0, None);
    }

    fn block_sound(&self, g: &TenantInner, dim: Dimension, pos: BlockPos, name: &str, vol: f32, pitch: f32, except: Option<i32>) {
        let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
        g.play_sound(dim, at, name, SOUND_BLOCKS, vol, pitch, except, self.compression);
    }

    fn slot_index(g: &TenantInner, eid: i32, hand: u8) -> usize {
        if hand == 1 {
            45
        } else {
            36 + g.players.get(&eid).map_or(0, |p| p.held_slot as usize % 9)
        }
    }

    pub(crate) fn hand_item(&self, g: &TenantInner, eid: i32, hand: u8) -> ItemStack {
        let i = Self::slot_index(g, eid, hand);
        g.players.get(&eid).map_or(ItemStack::EMPTY, |p| p.inventory.slots[i])
    }

    pub(crate) fn set_hand_item(&self, g: &mut TenantInner, eid: i32, hand: u8, stack: ItemStack) {
        let i = Self::slot_index(g, eid, hand);
        self.set_inv_slot(g, eid, i, stack);
    }

    pub(crate) fn set_inv_slot(&self, g: &mut TenantInner, eid: i32, i: usize, stack: ItemStack) {
        if let Some(p) = g.players.get_mut(&eid) {
            p.inventory.slots[i] = stack;
        }
        g.survival_dirty = true;
    }

    fn creative(g: &TenantInner, eid: i32) -> bool {
        g.players.get(&eid).is_some_and(|p| p.gamemode == 1)
    }

    /// `stack.consume(1, player)`.
    pub(crate) fn consume_hand(&self, g: &mut TenantInner, eid: i32, hand: u8) {
        if Self::creative(g, eid) {
            return;
        }
        let mut s = self.hand_item(g, eid, hand);
        if s.count <= 1 {
            s = ItemStack::EMPTY;
        } else {
            s.count -= 1;
        }
        self.set_hand_item(g, eid, hand, s);
    }

    /// `stack.hurtAndBreak(amount, player, slot)`.
    pub(crate) fn hurt_hand(&self, g: &mut TenantInner, eid: i32, hand: u8, amount: u16) {
        if Self::creative(g, eid) {
            return;
        }
        let mut s = self.hand_item(g, eid, hand);
        let seed = g.world_for_mut(Dimension::OVERWORLD).rand_u64();
        let broke = s.apply_durability_damage(amount, seed);
        let worn = self.hand_item(g, eid, hand);
        self.criterion_wear(g, eid, &worn, if broke { amount as i32 } else { s.damage as i32 - worn.damage as i32 });
        self.set_hand_item(g, eid, hand, s);
        if broke {
            self.award_stat(g, eid, super::stats::BROKEN, worn.item_id as u16, 1);
            // LivingEntity.onEquippedItemBroken: event 47 main hand, 48 off hand
            g.to_watchers(eid, encode_entity_event(eid, if hand == 1 { 48 } else { 47 }, self.compression));
        }
    }

    /// `player.addItem(stack)`, dropping what does not fit.
    pub(crate) fn give_or_drop(&self, g: &mut TenantInner, eid: i32, stack: ItemStack) {
        if stack.is_empty() {
            return;
        }
        let Some(p) = g.players.get_mut(&eid) else { return };
        let left = p.inventory.add_stack(stack);
        g.survival_dirty = true;
        if left > 0 {
            let mut rest = stack;
            rest.count = left;
            let (dim, x, y, z) = g.players.get(&eid).map(|p| (p.dimension, p.x, p.y + 1.32, p.z)).unwrap_or_default();
            self.spawn_dropped_item_locked(g, dim, rest, x, y, z);
        }
    }

    /// `ItemUtils.createFilledResult(stack, player, filled)`.
    pub(crate) fn fill_result(&self, g: &mut TenantInner, eid: i32, hand: u8, filled: ItemStack) {
        if Self::creative(g, eid) {
            let has = g.players.get(&eid).is_some_and(|p| p.inventory.slots.iter().any(|s| s.can_stack_with(&filled)));
            if !has {
                self.give_or_drop(g, eid, filled);
            }
            return;
        }
        let s = self.hand_item(g, eid, hand);
        if s.count <= 1 {
            self.set_hand_item(g, eid, hand, filled);
        } else {
            let mut left = s;
            left.count -= 1;
            self.set_hand_item(g, eid, hand, left);
            self.give_or_drop(g, eid, filled);
        }
    }

    /// `Block.popResource`.
    pub(crate) fn pop_resource(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, stack: ItemStack) {
        if !g.rules(dim).get_bool(super::gamerules::rule::DO_TILE_DROPS) {
            return;
        }
        let w = g.world_for_mut(dim);
        let mut r = || w.rand_f64() * 0.5 - 0.25;
        let (dx, dy, dz) = (r(), r(), r());
        // popResource: half the item height is subtracted
        self.spawn_dropped_item_locked(g, dim, stack, pos.x as f64 + 0.5 + dx, pos.y as f64 + 0.5 + dy - 0.125, pos.z as f64 + 0.5 + dz);
    }

    fn rand_pitch(&self, g: &mut TenantInner, dim: Dimension, base: f32, spread: f32) -> f32 {
        base + g.world_for_mut(dim).rand_f32() * spread
    }

    fn any_entity_in(&self, g: &TenantInner, dim: Dimension, b: &Aabb) -> bool {
        let dims = |t: u16| atomic_data::entity_def(t).map_or((0.6, 1.8), |d| (d.width as f64, d.height as f64));
        let hit = |x: f64, y: f64, z: f64, w: f64, h: f64| b.intersects(&Aabb::of_entity(x, y, z, w, h));
        g.players.values().any(|p| p.dimension == dim && p.gamemode != 3 && hit(p.x, p.y, p.z, 0.6, 1.8))
            || g.mobs.iter().any(|m| m.dimension == dim && { let (w, h) = dims(m.entity_type_id); hit(m.x, m.y, m.z, w, h) })
            || g.vehicles.iter().any(|m| m.dimension == dim && { let (w, h) = dims(m.entity_type_id); hit(m.x, m.y, m.z, w, h) })
            || g.generic_entities.iter().any(|m| m.dimension == dim && { let (w, h) = dims(m.entity_type_id); hit(m.x, m.y, m.z, w, h) })
            || g.dropped_items.iter().any(|m| m.dimension == dim && hit(m.x, m.y, m.z, 0.25, 0.25))
            || g.dying.iter().any(|d| d.dim == dim && hit(d.at[0], d.at[1], d.at[2], d.size.0, d.size.1))
    }

    /// `BlockState.useItemOn` for everything but container screens.
    pub(crate) fn block_use_item_on(&self, g: &mut TenantInner, c: &Click, interner: &SectionInterner) -> Use {
        let st = g.world_for_mut(c.dim).get_block(c.pos);
        let stack = self.hand_item(g, c.eid, c.hand);
        let iname = item_name(&stack);
        let name = name_of(st);
        let (dim, pos, eid) = (c.dim, c.pos, c.eid);
        match block_class(st) {
            C::CauldronBlock | C::LayeredCauldronBlock | C::LavaCauldronBlock => self.cauldron_use(g, c, st, &stack, interner),
            C::BeehiveBlock => {
                if int(st, "honey_level") < 5 {
                    return Use::TryEmpty;
                }
                if iname == "shears" {
                    self.block_sound(g, dim, pos, "block.beehive.shear", 1.0, 1.0, Some(eid));
                    self.pop_resource(g, dim, pos, item("honeycomb", 3));
                    self.hurt_hand(g, eid, c.hand, 1);
                    g.block_event(dim, Event::Shear, pos, eid);
                } else if iname == "glass_bottle" {
                    self.block_sound(g, dim, pos, "item.bottle.fill", 1.0, 1.0, Some(eid));
                    self.fill_result(g, eid, c.hand, item("honey_bottle", 1));
                    g.block_event(dim, Event::FluidPickup, pos, eid);
                } else {
                    return Use::TryEmpty;
                }
                self.honey_taken(g, dim, pos, st, eid, interner);
                Use::Success
            }
            C::CakeBlock => {
                if item_tagged(&stack, "candles") && int(st, "bites") == 0 {
                    self.consume_hand(g, eid, c.hand);
                    self.block_sound(g, dim, pos, "block.cake.add_candle", 1.0, 1.0, None);
                    self.set_state(g, dim, interner, pos, dflt(&format!("{iname}_cake")), 3);
                    g.block_event(dim, Event::BlockChange, pos, eid);
                    return Use::Success;
                }
                Use::TryEmpty
            }
            C::CampfireBlock => {
                let cookable = atomic_data::match_cooking(3, stack.item_id.max(0) as u16).is_some();
                if stack.is_empty() || !cookable {
                    return Use::TryEmpty;
                }
                if self.campfire_place_food(g, c, &stack) {
                    self.consume_hand(g, eid, c.hand);
                    g.block_event(dim, Event::BlockChange, pos, eid);
                    return Use::Success;
                }
                Use::Consume
            }
            C::CandleBlock => {
                if stack.is_empty() && flag(st, "lit") {
                    self.set_state(g, dim, interner, pos, setb(st, "lit", false), 11);
                    self.block_sound(g, dim, pos, "block.candle.extinguish", 1.0, 1.0, None);
                    g.block_event(dim, Event::BlockChange, pos, eid);
                    return Use::Success;
                }
                Use::TryEmpty
            }
            C::CandleCakeBlock => {
                if matches!(iname, "flint_and_steel" | "fire_charge") {
                    return Use::Pass;
                }
                if c.loc[1] - pos.y as f64 > 0.5 && stack.is_empty() && flag(st, "lit") {
                    self.set_state(g, dim, interner, pos, setb(st, "lit", false), 11);
                    self.block_sound(g, dim, pos, "block.candle.extinguish", 1.0, 1.0, None);
                    g.block_event(dim, Event::BlockChange, pos, eid);
                    return Use::Success;
                }
                Use::TryEmpty
            }
            C::ChiseledBookShelfBlock => {
                if !item_tagged(&stack, "bookshelf_books") {
                    return Use::TryEmpty;
                }
                let Some(slot) = bookshelf_slot(c, st) else { return Use::Pass };
                let p = format!("slot_{slot}_occupied");
                if flag(st, &p) {
                    return Use::TryEmpty;
                }
                self.consume_hand(g, eid, c.hand);
                self.set_shelf_slot(g, dim, pos, slot, super::container::one(&stack));
                let s = if iname == "enchanted_book" { "block.chiseled_bookshelf.insert.enchanted" } else { "block.chiseled_bookshelf.insert" };
                self.block_sound(g, dim, pos, s, 1.0, 1.0, None);
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::ComposterBlock => {
                let level = int(st, "level");
                if level == 8 || atomic_data::compost_chance(iname).is_none() {
                    return Use::TryEmpty;
                }
                if level < 7 {
                    let raise = self.compost(g, dim, pos, level, &stack);
                    g.level_event(dim, 1500, pos, raise as i32, false, self.compression);
                    if raise {
                        g.block_event(dim, Event::BlockChange, pos, eid);
                    }
                    self.consume_hand(g, eid, c.hand);
                }
                Use::Success
            }
            C::DecoratedPotBlock => {
                let cur = self.be_item(g, dim, pos, "item");
                let fits = !stack.is_empty() && (cur.is_empty() || (cur.can_stack_with(&stack) && cur.count < cur.max_stack_size()));
                if !fits {
                    return Use::TryEmpty;
                }
                let mut n = stack;
                n.count = cur.count + 1;
                self.consume_hand(g, eid, c.hand);
                self.be_set_item(g, dim, pos, "item", n);
                let pitch = 0.7 + 0.5 * n.count as f32 / n.max_stack_size() as f32;
                self.block_sound(g, dim, pos, "block.decorated_pot.insert", 1.0, pitch, None);
                // DecoratedPotBlockEntity.wobble: block event 1, style 0
                let block = atomic_data::state_to_block_id(st);
                self.world_act(g, dim, interner, |w, cx| {
                    eng::block_event(w, pos, block, 1, 0);
                    eng::container_changed(w, cx, pos);
                });
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::FlowerPotBlock => {
                let block = if iname == "azalea" || iname == "flowering_azalea" { format!("potted_{iname}_bush") } else { format!("potted_{iname}") };
                let Some(potted) = atomic_data::default_state_by_name(&block) else { return Use::TryEmpty };
                if name != "flower_pot" {
                    return Use::Consume;
                }
                self.set_state(g, dim, interner, pos, potted, 3);
                g.block_event(dim, Event::BlockChange, pos, eid);
                self.consume_hand(g, eid, c.hand);
                Use::Success
            }
            C::JukeboxBlock => {
                if flag(st, "has_record") || !super::traits::has(&stack, "jukebox_playable") {
                    return Use::TryEmpty;
                }
                self.consume_hand(g, eid, c.hand);
                self.set_record(g, dim, pos, super::container::one(&stack));
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::VaultBlock => {
                if self.insert_key(g, eid, c.hand, dim, pos, &stack) { Use::Success } else { Use::TryEmpty }
            }
            C::LecternBlock => {
                if flag(st, "has_book") {
                    return Use::TryEmpty;
                }
                if item_tagged(&stack, "lectern_books") {
                    let mut one = stack;
                    one.count = 1;
                    self.consume_hand(g, eid, c.hand);
                    self.book_on_lectern(g, dim, pos, Some(eid), &mut one);
                    self.set_lectern_book(g, dim, pos, one);
                    self.set_state(g, dim, interner, pos, setb(setb(st, "powered", false), "has_book", true), 3);
                    self.world_act(g, dim, interner, |w, cx| {
                        let b = atomic_data::state_to_block_id(st);
                        eng::update_neighbors_at(w, cx, rel(pos, Dir::Down), b);
                    });
                    self.block_entity_changed_locked(g, dim, pos, interner);
                    self.block_sound(g, dim, pos, "item.book.put", 1.0, 1.0, None);
                    g.block_event(dim, Event::BlockChange, pos, eid);
                    return Use::Success;
                }
                if stack.is_empty() && c.hand == 0 {
                    Use::Pass
                } else {
                    Use::TryEmpty
                }
            }
            C::LightBlock => {
                if iname == "light" {
                    Use::TryEmpty
                } else {
                    Use::Pass
                }
            }
            C::NoteBlock => {
                if item_tagged(&stack, "note_block_top_instruments") && c.face == Dir::Up {
                    Use::Pass
                } else {
                    Use::TryEmpty
                }
            }
            C::PumpkinBlock => {
                if iname != "shears" {
                    return Use::TryEmpty;
                }
                let d = if c.face.axis() == 1 { self.player_dir(g, eid).opposite() } else { c.face };
                self.block_sound(g, dim, pos, "block.pumpkin.carve", 1.0, 1.0, None);
                self.set_state(g, dim, interner, pos, with(dflt("carved_pumpkin"), "facing", d.name()), 11);
                let (dx, _, dz) = d.offset();
                self.spawn_dropped_item_locked(
                    g,
                    dim,
                    item("pumpkin_seeds", 4),
                    pos.x as f64 + 0.5 + dx as f64 * 0.65,
                    pos.y as f64 + 0.1,
                    pos.z as f64 + 0.5 + dz as f64 * 0.65,
                );
                self.hurt_hand(g, eid, c.hand, 1);
                g.block_event(dim, Event::Shear, pos, eid);
                Use::Success
            }
            C::RedStoneOreBlock => {
                if !flag(st, "lit") {
                    self.set_state(g, dim, interner, pos, setb(st, "lit", true), 3);
                }
                let placeable = blocks::item_to_placed_block(stack.item_id).is_some() && !stack.is_empty();
                if placeable && self.place_ctx(g, c, iname).can_place(g.world_for_mut(dim)) {
                    Use::Pass
                } else {
                    Use::Success
                }
            }
            C::RespawnAnchorBlock => {
                let charges = int(st, "charges");
                if iname == "glowstone" && charges < 4 {
                    self.set_state(g, dim, interner, pos, with(st, "charges", &(charges + 1).to_string()), 3);
                    self.block_sound(g, dim, pos, "block.respawn_anchor.charge", 1.0, 1.0, None);
                    g.block_event(dim, Event::BlockChange, pos, eid);
                    self.consume_hand(g, eid, c.hand);
                    return Use::Success;
                }
                let off = self.hand_item(g, eid, 1);
                if c.hand == 0 && item_name(&off) == "glowstone" && charges < 4 {
                    Use::Pass
                } else {
                    Use::TryEmpty
                }
            }
            C::SweetBerryBushBlock => {
                if int(st, "age") != 3 && iname == "bone_meal" {
                    Use::Pass
                } else {
                    Use::TryEmpty
                }
            }
            C::TntBlock => {
                if !matches!(iname, "flint_and_steel" | "fire_charge") {
                    return Use::TryEmpty;
                }
                if !g.rules(dim).get_bool(super::gamerules::rule::TNT_EXPLODES) {
                    return Use::Pass;
                }
                self.prime_tnt(g, dim, pos);
                self.set_state(g, dim, interner, pos, blocks::AIR, 11);
                if iname == "flint_and_steel" {
                    self.hurt_hand(g, eid, c.hand, 1);
                } else {
                    self.consume_hand(g, eid, c.hand);
                }
                Use::Success
            }
            _ => {
                if is_instance(st, C::SignBlock) {
                    // useItemOn falls through to the editor unless an applicator is held
                    return self.sign_use_item(g, c, &stack, st);
                }
                Use::TryEmpty
            }
        }
    }

    /// `BlockState.useWithoutItem` for everything but container screens.
    pub(crate) fn block_use_without_item(&self, g: &mut TenantInner, c: &Click, interner: &SectionInterner) -> Use {
        let st = g.world_for_mut(c.dim).get_block(c.pos);
        let name = name_of(st);
        let (dim, pos, eid) = (c.dim, c.pos, c.eid);
        let class = block_class(st);
        match class {
            C::CommandBlock => {
                if self.opens_command_block(g, eid, dim, pos) {
                    Use::Success
                } else {
                    Use::Pass
                }
            }
            C::LeverBlock => {
                self.world_act(g, dim, interner, |w, cx| eng::pull_lever(w, cx, pos));
                let pitch = if flag(st, "powered") { 0.5 } else { 0.6 };
                self.block_sound(g, dim, pos, "block.lever.click", 0.3, pitch, None);
                g.block_event(dim, if flag(st, "powered") { Event::BlockDeactivate } else { Event::BlockActivate }, pos, eid);
                Use::Success
            }
            C::ButtonBlock => {
                if flag(st, "powered") {
                    return Use::Consume;
                }
                self.world_act(g, dim, interner, |w, cx| eng::set_button(w, cx, pos, true, eid, false));
                self.block_sound(g, dim, pos, eng::set_sound(st, true), 1.0, 1.0, Some(eid));
                Use::Success
            }
            C::RepeaterBlock => {
                let d = int(st, "delay") % 4 + 1;
                self.set_state(g, dim, interner, pos, with(st, "delay", &d.to_string()), 3);
                Use::Success
            }
            C::ComparatorBlock => {
                let sub = prop(st, "mode") != Some("subtract");
                let ns = with(st, "mode", if sub { "subtract" } else { "compare" });
                self.block_sound(g, dim, pos, "block.comparator.click", 0.3, if sub { 0.55 } else { 0.5 }, Some(eid));
                self.world_act(g, dim, interner, |w, cx| {
                    eng::set_block(w, cx, pos, ns, 2, UPDATE_LIMIT);
                    eng::comparator_refresh(w, cx, pos, ns);
                });
                Use::Success
            }
            C::DaylightDetectorBlock => {
                let ns = setb(st, "inverted", !flag(st, "inverted"));
                let (darken, celestial) = crate::tenant::sky_darken_and_angle(g, dim);
                let angle = (celestial * std::f64::consts::TAU) as f32;
                self.world_act(g, dim, interner, |w, cx| {
                    eng::set_block(w, cx, pos, ns, 2, UPDATE_LIMIT);
                    eng::update_daylight_detector(w, cx, pos, darken, angle);
                });
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::RedStoneWireBlock => {
                if self.world_act(g, dim, interner, |w, cx| eng::wire_toggle(w, cx, pos)) {
                    Use::Success
                } else {
                    Use::Pass
                }
            }
            C::NoteBlock => {
                let n = (int(st, "note") + 1) % 25;
                self.set_state(g, dim, interner, pos, with(st, "note", &n.to_string()), 3);
                self.play_note(g, dim, pos, eid, interner);
                Use::Success
            }
            C::CakeBlock => self.eat_cake(g, c, st, interner),
            C::CandleCakeBlock => {
                let r = self.eat_cake(g, c, dflt("cake"), interner);
                if r.consumes() {
                    self.pop_resource(g, dim, pos, item(name.trim_end_matches("_cake"), 1));
                }
                r
            }
            C::CaveVinesBlock | C::CaveVinesPlantBlock => {
                if !flag(st, "berries") {
                    return Use::Pass;
                }
                self.pop_resource(g, dim, pos, item("glow_berries", 1));
                let pitch = self.rand_pitch(g, dim, 0.8, 0.4);
                self.block_sound(g, dim, pos, "block.cave_vines.pick_berries", 1.0, pitch, None);
                self.set_state(g, dim, interner, pos, setb(st, "berries", false), 2);
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::SweetBerryBushBlock => {
                let age = int(st, "age");
                if age <= 1 {
                    return Use::Pass;
                }
                let n = 1 + g.world_for_mut(dim).rand_int(2) as u8 + (age == 3) as u8;
                self.pop_resource(g, dim, pos, item("sweet_berries", n));
                let pitch = self.rand_pitch(g, dim, 0.8, 0.4);
                self.block_sound(g, dim, pos, "block.sweet_berry_bush.pick_berries", 1.0, pitch, None);
                self.set_state(g, dim, interner, pos, with(st, "age", "1"), 2);
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::ComposterBlock => {
                if int(st, "level") != 8 {
                    return Use::Pass;
                }
                self.empty_composter(g, dim, pos, interner);
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::FlowerPotBlock => {
                if name == "flower_pot" {
                    return Use::Consume;
                }
                let plant = name.trim_start_matches("potted_").trim_end_matches("_bush");
                let plant = if name.ends_with("azalea_bush") { plant } else { name.trim_start_matches("potted_") };
                self.give_or_drop(g, eid, item(plant, 1));
                self.set_state(g, dim, interner, pos, dflt("flower_pot"), 3);
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::ChiseledBookShelfBlock => {
                let Some(slot) = bookshelf_slot(c, st) else { return Use::Pass };
                let p = format!("slot_{slot}_occupied");
                if !flag(st, &p) {
                    return Use::Consume;
                }
                let book = self.nbt_items(g, dim, pos, 6)[slot];
                let s = if item_name(&book) == "enchanted_book" { "block.chiseled_bookshelf.pickup.enchanted" } else { "block.chiseled_bookshelf.pickup" };
                self.block_sound(g, dim, pos, s, 1.0, 1.0, None);
                self.set_shelf_slot(g, dim, pos, slot, ItemStack::EMPTY);
                self.give_or_drop(g, eid, book);
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::DecoratedPotBlock => {
                self.block_sound(g, dim, pos, "block.decorated_pot.insert_fail", 1.0, 1.0, None);
                let block = atomic_data::state_to_block_id(st);
                self.world_act(g, dim, interner, |w, _| eng::block_event(w, pos, block, 1, 1));
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            C::DragonEggBlock => {
                self.egg_escapes(g, dim, pos, st, interner);
                Use::Success
            }
            C::JukeboxBlock => {
                if !flag(st, "has_record") {
                    return Use::Pass;
                }
                let disc = self.be_item(g, dim, pos, "RecordItem");
                self.set_record(g, dim, pos, ItemStack::EMPTY);
                g.block_event(dim, Event::BlockChange, pos, -1);
                self.spawn_dropped_item_locked(g, dim, disc, pos.x as f64 + 0.5, pos.y as f64 + 1.01, pos.z as f64 + 0.5);
                Use::Success
            }
            C::LecternBlock => {
                if flag(st, "has_book") {
                    Use::TryEmpty // the caller opens the lectern menu
                } else {
                    Use::Consume
                }
            }
            C::LightBlock => {
                if Self::creative(g, eid) {
                    let l = (int(st, "level") + 1) % 16;
                    self.set_state(g, dim, interner, pos, with(st, "level", &l.to_string()), 2);
                    return Use::Success;
                }
                Use::Consume
            }
            C::BellBlock => {
                let y = c.loc[1] - pos.y as f64;
                let f = prop(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::North);
                let proper = c.face.axis() != 1
                    && y <= 0.8124
                    && match prop(st, "attachment") {
                        Some("floor") => f.axis() == c.face.axis(),
                        Some("ceiling") => true,
                        _ => f.axis() != c.face.axis(),
                    };
                if !proper {
                    return Use::Pass;
                }
                self.world_act(g, dim, interner, |w, cx| behavior::ring_bell(w, cx, pos, st, c.face, eid));
                Use::Success
            }
            C::RespawnAnchorBlock => self.use_respawn_anchor(g, c, st, interner),
            _ if is_instance(st, C::BedBlock) => self.use_bed(g, c, interner),
            _ if is_instance(st, C::DoorBlock) => {
                if name == "iron_door" {
                    return Use::Pass;
                }
                let open = !flag(st, "open");
                self.set_state(g, dim, interner, pos, setb(st, "open", open), 10);
                let s = eng::set_sound(st, open);
                let pitch = self.rand_pitch(g, dim, 0.9, 0.1);
                self.block_sound(g, dim, pos, s, 1.0, pitch, Some(eid));
                g.block_event(dim, if open { Event::BlockOpen } else { Event::BlockClose }, pos, eid);
                Use::Success
            }
            _ if is_instance(st, C::TrapDoorBlock) => {
                if name == "iron_trapdoor" {
                    return Use::Pass;
                }
                let open = !flag(st, "open");
                self.world_act(g, dim, interner, |w, cx| {
                    eng::set_block(w, cx, pos, setb(st, "open", open), 2, UPDATE_LIMIT);
                    if flag(st, "waterlogged") {
                        fluids::schedule_water(w, cx, pos);
                    }
                });
                let s = eng::set_sound(st, open);
                let pitch = self.rand_pitch(g, dim, 0.9, 0.1);
                self.block_sound(g, dim, pos, s, 1.0, pitch, Some(eid));
                g.block_event(dim, if open { Event::BlockOpen } else { Event::BlockClose }, pos, eid);
                Use::Success
            }
            _ if is_instance(st, C::FenceGateBlock) => {
                let open = !flag(st, "open");
                let mut ns = st;
                if open {
                    let d = self.player_dir(g, eid);
                    if prop(st, "facing") == Some(d.opposite().name()) {
                        ns = with(ns, "facing", d.name());
                    }
                }
                self.set_state(g, dim, interner, pos, setb(ns, "open", open), 10);
                let s = eng::set_sound(st, open);
                let pitch = self.rand_pitch(g, dim, 0.9, 0.1);
                self.block_sound(g, dim, pos, s, 1.0, pitch, Some(eid));
                g.block_event(dim, if open { Event::BlockOpen } else { Event::BlockClose }, pos, eid);
                Use::Success
            }
            _ if is_instance(st, C::SignBlock) => {
                self.open_sign_editor(g, c);
                Use::Success
            }
            _ => Use::Pass,
        }
    }

    /// `NoteBlock.playNote`: only with air above (or a mob head instrument).
    pub(crate) fn play_note(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, by: i32, interner: &SectionInterner) {
        let w = g.world_for_mut(dim);
        let st = w.get_block(pos);
        let ins = prop(st, "instrument").unwrap_or("harp");
        let i = atomic_data::state_props::INSTRUMENTS.iter().position(|n| *n == ins).unwrap_or(0);
        let head = atomic_data::state_props::instrument_works_above(i as u8);
        if !head && !blocks::is_air(w.get_block(rel(pos, Dir::Up))) {
            return;
        }
        let block = atomic_data::state_to_block_id(st);
        self.world_act(g, dim, interner, |w, _| eng::block_event(w, pos, block, 0, 0));
        g.block_event(dim, Event::NoteBlockPlay, pos, by);
        crate::mob::beasts::hear_note(g, dim, pos);
        // NoteBlock.triggerEvent
        let pitch = if head { 1.0 } else { note_pitch(int(st, "note")) };
        if i < 22 {
            let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
            // SoundSource.RECORDS
            g.play_sound(dim, at, NOTE_SOUNDS[i], 2, 3.0, pitch, None, self.compression);
        }
    }

    pub(crate) fn player_dir(&self, g: &TenantInner, eid: i32) -> Dir {
        g.players.get(&eid).map_or(Dir::South, |p| placement::dir_from_yaw(p.yaw))
    }

    fn eat_cake(&self, g: &mut TenantInner, c: &Click, st: u16, interner: &SectionInterner) -> Use {
        let Some(p) = g.players.get_mut(&c.eid) else { return Use::Pass };
        if p.vitals.food >= 20 && p.gamemode != 1 {
            return Use::Pass;
        }
        super::living::food_add(&mut p.vitals, 2, 0.4);
        let bites = int(st, "bites");
        let ns = if bites < 6 { with(st, "bites", &(bites + 1).to_string()) } else { blocks::AIR };
        g.block_event(c.dim, Event::Eat, c.pos, c.eid);
        self.set_state(g, c.dim, interner, c.pos, ns, 3);
        if bites >= 6 {
            g.block_event(c.dim, Event::BlockDestroy, c.pos, c.eid);
        }
        Use::Success
    }

    // -----------------------------------------------------------------------------------------
    // Simple block entity storage (NBT compounds)
    // -----------------------------------------------------------------------------------------

    pub(crate) fn be_item(&self, g: &TenantInner, dim: Dimension, pos: BlockPos, key: &str) -> ItemStack {
        g.block_entity_extra
            .get(&(dim, pos))
            .and_then(|c| c.get(key))
            .and_then(Tag::as_compound)
            .and_then(super::cmd_data::item_from_nbt)
            .unwrap_or(ItemStack::EMPTY)
    }

    pub(crate) fn be_set_item(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, key: &str, s: ItemStack) {
        let e = g.block_entity_extra.entry((dim, pos)).or_insert_with(Compound::new);
        if s.is_empty() {
            e.remove(key);
        } else {
            e.put(key, Tag::Compound(super::entity_nbt::item_nbt(&s)));
        }
        g.block_entities.entry((dim, pos)).or_insert(crate::inventory::BlockEntityState::Generic);
        g.survival_dirty = true;
    }

    /// `BlockItem.updateBlockStateFromTag`: the state a stack asks for.
    pub(crate) fn state_from_stack(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, stack: &ItemStack, interner: &SectionInterner) -> u16 {
        let Some(t) = super::traits::get(stack, "block_state").filter(|_| stack.extra().is_some()) else { return st };
        let mut ns = st;
        for (k, v) in t.as_compound().into_iter().flat_map(|c| &c.0) {
            let v = v.as_str().map_or_else(|| super::nbt::to_snbt(v), str::to_string);
            ns = atomic_data::block_state::with_property(ns, k, &v).unwrap_or(ns);
        }
        if ns != st {
            self.set_state(g, dim, interner, pos, ns, 2);
        }
        ns
    }

    /// Block entity created by a placed block, filled from the item (`updateCustomBlockEntityTag`,
    /// `applyComponentsFromItemStack`).
    pub(crate) fn placed_block_entity(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, stack: &ItemStack, by: Option<i32>) {
        let Some(be) = super::cmd_world::default_block_entity(st) else { return };
        if g.block_entities.contains_key(&(dim, pos)) {
            return;
        }
        let mut c = Compound::new();
        if stack.extra().is_some() {
            let kind = atomic_world::wire::block_entity_type(st).and_then(|t| atomic_data::generated::block_entities::BLOCK_ENTITY_TYPES.get(t as usize));
            let master = by.and_then(|e| g.players.get(&e)).is_some_and(|p| p.gamemode == 1 && g.allows(p.entity_id, crate::permissions::GAME_MASTER));
            let guarded = matches!(kind, Some(&("command_block" | "lectern" | "sign" | "hanging_sign" | "mob_spawner" | "trial_spawner")));
            if let Some(Tag::Compound(d)) = super::traits::get(stack, "block_entity_data").as_deref().filter(|_| master || !guarded) {
                let same = d.get("id").and_then(Tag::as_str).map(|i| i.trim_start_matches("minecraft:")) == kind.copied();
                if same {
                    c = d.clone();
                }
            }
            super::be_nbt::from_stack(st, stack, &mut c);
        }
        if c.is_empty() {
            g.block_entities.insert((dim, pos), be);
            if let Some(extra) = super::cmd_world::default_block_entity_extra(st) {
                g.block_entity_extra.insert((dim, pos), extra);
            }
            g.survival_dirty = true;
        } else {
            self.set_block_entity(g, dim, pos, &c);
        }
    }

    /// The four items over a campfire with their cooking times.
    fn campfire_food(&self, g: &TenantInner, dim: Dimension, pos: BlockPos) -> [(ItemStack, i32, i32); 4] {
        let mut out = [(ItemStack::EMPTY, 0, 0); 4];
        let Some(e) = g.block_entity_extra.get(&(dim, pos)) else { return out };
        if let Some(Tag::List(l)) = e.get("Items") {
            for i in l.iter().filter_map(Tag::as_compound) {
                let k = i.get("Slot").and_then(Tag::as_f64).unwrap_or(0.0) as usize;
                if let (Some(s), Some(item)) = (out.get_mut(k), super::cmd_data::item_from_nbt(i)) {
                    s.0 = item;
                }
            }
        }
        let times = |k: &str| if let Some(Tag::IntArray(a)) = e.get(k) { a.clone() } else { Vec::new() };
        for (i, t) in times("CookingTimes").into_iter().take(4).enumerate() {
            out[i].1 = t;
        }
        for (i, t) in times("CookingTotalTimes").into_iter().take(4).enumerate() {
            out[i].2 = t;
        }
        out
    }

    fn set_campfire_food(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, food: &[(ItemStack, i32, i32); 4]) {
        let items = food.iter().enumerate().filter(|(_, f)| !f.0.is_empty()).map(|(k, f)| {
            let mut c = super::entity_nbt::item_nbt(&f.0);
            c.put("Slot", Tag::Byte(k as i8));
            Tag::Compound(c)
        });
        let items = Tag::List(items.collect());
        let e = g.block_entity_extra.entry((dim, pos)).or_insert_with(Compound::new);
        e.put("Items", items);
        e.put("CookingTimes", Tag::IntArray(food.iter().map(|f| f.1).collect()));
        e.put("CookingTotalTimes", Tag::IntArray(food.iter().map(|f| f.2).collect()));
        g.block_entities.entry((dim, pos)).or_insert(crate::inventory::BlockEntityState::Generic);
        g.survival_dirty = true;
    }

    /// `CampfireBlockEntity.placeFood`.
    fn campfire_place_food(&self, g: &mut TenantInner, c: &Click, stack: &ItemStack) -> bool {
        let mut food = self.campfire_food(g, c.dim, c.pos);
        let Some(slot) = food.iter_mut().find(|f| f.0.is_empty()) else { return false };
        let mut one = *stack;
        one.count = 1;
        *slot = (one, 0, atomic_data::match_cooking(3, stack.item_id.max(0) as u16).map_or(600, |r| r.cook_ticks as i32));
        self.set_campfire_food(g, c.dim, c.pos, &food);
        g.campfires.insert((c.dim, c.pos));
        g.block_changed(c.dim, c.pos);
        true
    }

    /// `CampfireBlockEntity.cookTick` / `cooldownTick` for every campfire holding food.
    pub(crate) fn tick_campfires(&self, g: &mut TenantInner, interner: &SectionInterner) {
        if g.campfires.is_empty() {
            return;
        }
        let all: Vec<(Dimension, BlockPos)> = g.campfires.iter().copied().collect();
        for (dim, pos) in all {
            if !super::block_entities::ticks_here(g, dim, pos) || !g.world_for_mut(dim).awake(pos.x as f64, pos.z as f64) {
                continue;
            }
            let st = g.world_for_mut(dim).get_block(pos);
            if block_class(st) != C::CampfireBlock {
                g.campfires.remove(&(dim, pos));
                continue;
            }
            let lit = flag(st, "lit");
            let mut any = false;
            let mut slots = self.campfire_food(g, dim, pos);
            for i in 0..4 {
                let (food, mut t, total) = slots[i];
                if food.is_empty() {
                    continue;
                }
                any = true;
                if lit {
                    t += 1;
                } else {
                    t = (t - 2).clamp(0, total);
                }
                slots[i].1 = t;
                if lit && t >= total {
                    let out = atomic_data::match_cooking(3, food.item_id.max(0) as u16).map_or(food, |r| ItemStack::new(r.output_id as i32, 1));
                    slots[i].0 = ItemStack::EMPTY;
                    // Containers.dropItemStack
                    let w = g.world_for_mut(dim);
                    let (a, b, d) = (w.rand_f64() * 0.75 + 0.125, w.rand_f64() * 0.75, w.rand_f64() * 0.75 + 0.125);
                    self.spawn_dropped_item_locked(g, dim, out, pos.x as f64 + a, pos.y as f64 + b, pos.z as f64 + d);
                    g.block_changed(dim, pos);
                    let _ = interner;
                }
            }
            if any {
                self.set_campfire_food(g, dim, pos, &slots);
            }
            if !any {
                g.campfires.remove(&(dim, pos));
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Cauldrons
    // -----------------------------------------------------------------------------------------

    /// `CauldronInteraction` maps.
    fn cauldron_use(&self, g: &mut TenantInner, c: &Click, st: u16, stack: &ItemStack, interner: &SectionInterner) -> Use {
        let (dim, pos, eid, hand) = (c.dim, c.pos, c.eid, c.hand);
        let name = name_of(st);
        let iname = item_name(stack);
        let level = int(st, "level");
        let empty = |filled: &'static str, snd: &'static str| {
            (item(filled, 1), snd)
        };
        // emptyBucket interactions work on every cauldron
        let full = match iname {
            "water_bucket" => Some((with(dflt("water_cauldron"), "level", "3"), "item.bucket.empty")),
            "lava_bucket" => Some((dflt("lava_cauldron"), "item.bucket.empty_lava")),
            "powder_snow_bucket" => Some((with(dflt("powder_snow_cauldron"), "level", "3"), "item.bucket.empty_powder_snow")),
            _ => None,
        };
        if let Some((ns, snd)) = full {
            // lava and powder snow refuse to pour into a submerged cauldron
            if iname != "water_bucket" && Fluid::of(g.world_for_mut(dim).get_block(rel(pos, Dir::Up))).kind == fluids::WATER {
                return Use::Consume;
            }
            self.fill_result(g, eid, hand, item("bucket", 1));
            self.set_state(g, dim, interner, pos, ns, 3);
            self.block_sound(g, dim, pos, snd, 1.0, 1.0, None);
            g.block_event(dim, Event::FluidPlace, pos, -1);
            return Use::Success;
        }
        match (name, iname) {
            ("cauldron", "potion") if stack.potion().is_some_and(is_water_potion) => {
                self.fill_result(g, eid, hand, item("glass_bottle", 1));
                self.set_state(g, dim, interner, pos, with(dflt("water_cauldron"), "level", "1"), 3);
                self.block_sound(g, dim, pos, "item.bottle.empty", 1.0, 1.0, None);
                g.block_event(dim, Event::FluidPlace, pos, -1);
                Use::Success
            }
            ("water_cauldron", "bucket") | ("powder_snow_cauldron", "bucket") if level == 3 => {
                let (f, s) = if name == "water_cauldron" { empty("water_bucket", "item.bucket.fill") } else { empty("powder_snow_bucket", "item.bucket.fill_powder_snow") };
                self.fill_result(g, eid, hand, f);
                self.set_state(g, dim, interner, pos, dflt("cauldron"), 3);
                self.block_sound(g, dim, pos, s, 1.0, 1.0, None);
                g.block_event(dim, Event::FluidPickup, pos, -1);
                Use::Success
            }
            ("lava_cauldron", "bucket") => {
                self.fill_result(g, eid, hand, item("lava_bucket", 1));
                self.set_state(g, dim, interner, pos, dflt("cauldron"), 3);
                self.block_sound(g, dim, pos, "item.bucket.fill_lava", 1.0, 1.0, None);
                g.block_event(dim, Event::FluidPickup, pos, -1);
                Use::Success
            }
            ("water_cauldron", "glass_bottle") => {
                let mut bottle = item("potion", 1);
                bottle.set_potion(water_potion_id());
                self.fill_result(g, eid, hand, bottle);
                self.lower_cauldron(g, dim, pos, st, interner);
                self.block_sound(g, dim, pos, "item.bottle.fill", 1.0, 1.0, None);
                g.block_event(dim, Event::FluidPickup, pos, -1);
                Use::Success
            }
            ("water_cauldron", "potion") if stack.potion().is_some_and(is_water_potion) => {
                if level == 3 {
                    return Use::TryEmpty;
                }
                self.fill_result(g, eid, hand, item("glass_bottle", 1));
                self.set_state(g, dim, interner, pos, with(st, "level", &(level + 1).to_string()), 3);
                self.block_sound(g, dim, pos, "item.bottle.empty", 1.0, 1.0, None);
                g.block_event(dim, Event::FluidPlace, pos, -1);
                Use::Success
            }
            ("water_cauldron", n) if n.ends_with("_shulker_box") => {
                let mut s = item("shulker_box", 1);
                if let Some(x) = stack.extra() {
                    s.set_extra((*x).clone());
                }
                self.set_hand_item(g, eid, hand, s);
                self.lower_cauldron(g, dim, pos, st, interner);
                Use::Success
            }
            ("water_cauldron", n) if n.ends_with("_banner") => {
                let Some(Tag::List(mut layers)) = stack.component("banner_patterns").and_then(|c| super::nbt::parse_snbt(&c).ok()) else { return Use::TryEmpty };
                if layers.pop().is_none() {
                    return Use::TryEmpty;
                }
                let mut s = ItemStack { count: 1, ..*stack };
                if layers.is_empty() {
                    s.modify_extra(|e| e.components.retain(|c| c.0 != "banner_patterns"));
                } else {
                    s.set_component("banner_patterns", &super::nbt::to_snbt(&Tag::List(layers)));
                }
                self.lower_cauldron(g, dim, pos, st, interner);
                self.fill_result(g, eid, hand, s);
                Use::Success
            }
            ("water_cauldron", _) if item_tagged(stack, "dyeable") && stack.dyed_color().is_some() => {
                let mut s = *stack;
                s.set_dyed_color(None);
                self.set_hand_item(g, eid, hand, s);
                self.lower_cauldron(g, dim, pos, st, interner);
                Use::Success
            }
            _ => Use::TryEmpty,
        }
    }

    /// `LayeredCauldronBlock.lowerFillLevel`.
    pub(crate) fn lower_cauldron(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, interner: &SectionInterner) {
        let l = int(st, "level") - 1;
        let ns = if l <= 0 { dflt("cauldron") } else { with(st, "level", &l.to_string()) };
        self.set_state(g, dim, interner, pos, ns, 3);
        g.block_event(dim, Event::BlockChange, pos, -1);
    }

    // -----------------------------------------------------------------------------------------
    // Signs
    // -----------------------------------------------------------------------------------------

    /// `SignBlockEntity.isFacingFrontText(player)`.
    fn sign_front(&self, g: &TenantInner, c: &Click, st: u16) -> bool {
        let Some(p) = g.players.get(&c.eid) else { return true };
        let rot = match prop(st, "rotation") {
            Some(r) => r.parse::<f32>().unwrap_or(0.0) * 22.5,
            None => match prop(st, "facing") {
                Some("south") => 0.0,
                Some("west") => 90.0,
                Some("north") => 180.0,
                _ => 270.0,
            },
        };
        let (dx, dz) = (p.x - (c.pos.x as f64 + 0.5), p.z - (c.pos.z as f64 + 0.5));
        let angle = (crate::mob::atan2(dz, dx).to_degrees() as f32) - 90.0;
        let diff = ((rot - angle + 180.0).rem_euclid(360.0) - 180.0).abs();
        diff <= 90.0
    }

    fn sign_waxed(&self, g: &TenantInner, c: &Click) -> bool {
        g.block_entity_extra.get(&(c.dim, c.pos)).and_then(|e| e.get("is_waxed")).and_then(Tag::as_f64).is_some_and(|v| v != 0.0)
    }

    fn sign_use_item(&self, g: &mut TenantInner, c: &Click, stack: &ItemStack, st: u16) -> Use {
        let iname = item_name(stack);
        if self.sign_waxed(g, c) {
            return Use::TryEmpty;
        }
        let front = self.sign_front(g, c, st);
        let side = if front { "front_text" } else { "back_text" };
        let e = g.block_entity_extra.entry((c.dim, c.pos)).or_insert_with(Compound::new);
        let mut text = e.get(side).and_then(Tag::as_compound).cloned().unwrap_or_else(Compound::new);
        let has_text = match text.get("messages") {
            Some(Tag::List(l)) => l.iter().any(|m| m.as_str().is_some_and(|s| !s.is_empty() && s != "\"\"")),
            _ => false,
        };
        let snd = if iname == "honeycomb" {
            e.put("is_waxed", Tag::Byte(1));
            None
        } else if iname == "glow_ink_sac" || iname == "ink_sac" {
            let glow = iname == "glow_ink_sac";
            let cur = text.get("has_glowing_text").and_then(Tag::as_f64).is_some_and(|v| v != 0.0);
            if !has_text || cur == glow {
                return Use::TryEmpty;
            }
            text.put("has_glowing_text", Tag::Byte(glow as i8));
            e.put(side, Tag::Compound(text));
            Some(if glow { "item.glow_ink_sac.use" } else { "item.ink_sac.use" })
        } else if let Some(color) = iname.strip_suffix("_dye") {
            let cur = text.get("color").and_then(Tag::as_str).unwrap_or("black").to_string();
            if !has_text || cur == color {
                return Use::TryEmpty;
            }
            text.put("color", Tag::String(color.to_string()));
            e.put(side, Tag::Compound(text));
            Some("item.dye.use")
        } else {
            return Use::TryEmpty;
        };
        g.survival_dirty = true;
        g.block_changed(c.dim, c.pos);
        match snd {
            Some(s) => self.block_sound(g, c.dim, c.pos, s, 1.0, 1.0, None),
            None => g.level_event(c.dim, 3003, c.pos, 0, false, self.compression),
        }
        g.block_event(c.dim, Event::BlockChange, c.pos, c.eid);
        self.consume_hand(g, c.eid, c.hand);
        Use::Success
    }

    pub(crate) fn open_sign_editor(&self, g: &mut TenantInner, c: &Click) {
        let st = g.world_for_mut(c.dim).get_block(c.pos);
        if self.sign_waxed(g, c) {
            self.block_sound(g, c.dim, c.pos, "block.sign.waxed_interact_fail", 1.0, 1.0, None);
            return;
        }
        let front = self.sign_front(g, c, st);
        let at = Some((c.dim, c.pos));
        if g.players.values().any(|p| p.entity_id != c.eid && p.editing_sign == at) {
            return;
        }
        if let Some(p) = g.players.get_mut(&c.eid) {
            p.editing_sign = at;
            let _ = p.tx.try_send(encode_block_update(c.pos, st as i32, self.compression));
            let _ = p.tx.try_send(encode_open_sign_editor(c.pos, front, self.compression));
        }
    }

    /// `SignBlockEntity.updateSignText`
    pub fn handle_sign_update(&self, eid: i32, pos: BlockPos, front: bool, lines: [String; 4]) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get_mut(&eid) else { return };
        let dim = p.dimension;
        if p.editing_sign.take() != Some((dim, pos)) || !is_instance(g.world_for_mut(dim).get_block(pos), C::SignBlock) {
            return;
        }
        let e = g.block_entity_extra.entry((dim, pos)).or_insert_with(Compound::new);
        if e.get("is_waxed").and_then(Tag::as_f64).is_some_and(|v| v != 0.0) {
            return;
        }
        let side = if front { "front_text" } else { "back_text" };
        let mut text = e.get(side).and_then(Tag::as_compound).cloned().unwrap_or_default();
        // ChatFormatting.stripFormatting, 384 characters at most
        let clean = |s: &String| {
            let mut out = String::new();
            let mut it = s.chars().take(384);
            while let Some(c) = it.next() {
                if c == '\u{a7}' {
                    it.next();
                } else if c >= ' ' && c != '\u{7f}' {
                    out.push(c);
                }
            }
            Tag::String(out)
        };
        text.put("messages", Tag::List(lines.iter().map(clean).collect()));
        e.put(side, Tag::Compound(text));
        g.block_entities.entry((dim, pos)).or_insert(crate::inventory::BlockEntityState::Generic);
        g.survival_dirty = true;
        g.block_changed(dim, pos);
    }

    // -----------------------------------------------------------------------------------------
    // Item.useOn
    // -----------------------------------------------------------------------------------------

    fn place_ctx(&self, g: &mut TenantInner, c: &Click, iname: &'static str) -> PlaceCtx {
        let (yaw, pitch, sneak) = g.players.get(&c.eid).map(|p| (p.yaw, p.pitch, p.vitals.is_sneaking)).unwrap_or_default();
        PlaceCtx::new(g.world_for_mut(c.dim), c.pos, c.face, c.loc, c.inside, yaw, pitch, sneak, iname)
    }

    /// `ItemStack.useOn(context)`.
    pub(crate) fn item_use_on(&self, g: &mut TenantInner, c: &Click, interner: &SectionInterner) -> Use {
        let stack = self.hand_item(g, c.eid, c.hand);
        if stack.is_empty() {
            return Use::Pass;
        }
        let iname = item_name(&stack);
        let (dim, pos, eid, hand) = (c.dim, c.pos, c.eid, c.hand);
        let st = g.world_for_mut(dim).get_block(pos);
        if g.players.get(&eid).is_some_and(|p| p.gamemode == 2) && !super::traits::allows(&stack, "can_place_on", st) {
            return Use::Pass;
        }
        let name = name_of(st);
        let above = rel(pos, Dir::Up);
        let relative = rel(pos, c.face);
        if iname.ends_with("_axe") {
            // playerHasBlockingItemUseIntent
            let off = self.hand_item(g, eid, 1);
            let sneak = g.players.get(&eid).is_some_and(|p| p.vitals.is_sneaking);
            if hand == 0 && super::traits::has(&off, "blocks_attacks") && !sneak {
                return Use::Pass;
            }
            let (ns, snd, event) = if let Some(s) = stripped(name) {
                (with_properties_of(dflt(&s), st), "item.axe.strip", None)
            } else if let Some(s) = atomic_data::scrape_copper_state(st) {
                (s, "item.axe.scrape", Some(3005))
            } else if let Some(s) = atomic_data::unwax_copper_state(st) {
                (s, "item.axe.wax_off", Some(3004))
            } else {
                return Use::Pass;
            };
            self.block_sound(g, dim, pos, snd, 1.0, 1.0, Some(eid));
            if let Some(e) = event {
                g.level_event(dim, e, pos, 0, false, self.compression);
            }
            self.set_state(g, dim, interner, pos, ns, 11);
            g.block_event(dim, Event::BlockChange, pos, eid);
            self.hurt_hand(g, eid, hand, 1);
            return Use::Success;
        }
        if iname.ends_with("_shovel") {
            if c.face == Dir::Down {
                return Use::Pass;
            }
            let air = blocks::is_air(g.world_for_mut(dim).get_block(above));
            let ns = if matches!(name, "grass_block" | "dirt" | "podzol" | "coarse_dirt" | "mycelium" | "rooted_dirt") && air {
                self.block_sound(g, dim, pos, "item.shovel.flatten", 1.0, 1.0, Some(eid));
                dflt("dirt_path")
            } else if block_class(st) == C::CampfireBlock && flag(st, "lit") {
                g.level_event(dim, 1009, pos, 0, false, self.compression);
                setb(st, "lit", false)
            } else {
                return Use::Pass;
            };
            self.set_state(g, dim, interner, pos, ns, 11);
            g.block_event(dim, Event::BlockChange, pos, eid);
            self.hurt_hand(g, eid, hand, 1);
            return Use::Success;
        }
        if iname.ends_with("_hoe") {
            let air = c.face != Dir::Down && blocks::is_air(g.world_for_mut(dim).get_block(above));
            let ns = match name {
                "grass_block" | "dirt_path" | "dirt" if air => dflt("farmland"),
                "coarse_dirt" if air => dflt("dirt"),
                "rooted_dirt" => dflt("dirt"),
                _ => return Use::Pass,
            };
            self.block_sound(g, dim, pos, "item.hoe.till", 1.0, 1.0, Some(eid));
            self.set_state(g, dim, interner, pos, ns, 11);
            g.block_event(dim, Event::BlockChange, pos, eid);
            if name == "rooted_dirt" {
                self.pop_resource_from_face(g, dim, pos, c.face, item("hanging_roots", 1));
            }
            self.hurt_hand(g, eid, hand, 1);
            return Use::Success;
        }
        match iname {
            "bone_meal" => {
                let ok = self.world_act(g, dim, interner, |w, cx| bonemeal::grow_crop(w, cx, pos));
                if ok {
                    self.consume_hand(g, eid, hand);
                    g.level_event(dim, 1505, pos, 15, false, self.compression);
                    g.entity_event(Event::ItemInteractFinish, eid, eid);
                    return Use::Success;
                }
                let sturdy = eng::face_sturdy(st, c.face);
                if sturdy && self.world_act(g, dim, interner, |w, cx| bonemeal::grow_water_plant(w, cx, relative, Some(c.face), false)) {
                    self.consume_hand(g, eid, hand);
                    g.level_event(dim, 1505, relative, 15, false, self.compression);
                    g.entity_event(Event::ItemInteractFinish, eid, eid);
                    return Use::Success;
                }
                Use::Pass
            }
            "brush" => {
                self.starts_brushing(g, eid, hand);
                Use::Success
            }
            "compass" if name == "lodestone" => {
                self.lock_compass(g, eid, hand, dim, pos);
                Use::Success
            }
            "debug_stick" => {
                if self.debug_stick(g, eid, hand, dim, pos, true, interner) {
                    Use::Success
                } else {
                    Use::Fail
                }
            }
            "honeycomb" => {
                let Some(ns) = atomic_data::wax_copper_state(st) else { return Use::Pass };
                self.consume_hand(g, eid, hand);
                self.set_state(g, dim, interner, pos, ns, 11);
                g.level_event(dim, 3003, pos, 0, false, self.compression);
                g.block_event(dim, Event::BlockChange, pos, eid);
                Use::Success
            }
            "flint_and_steel" | "fire_charge" => {
                let steel = iname == "flint_and_steel";
                let can_light = match block_class(st) {
                    C::CampfireBlock | C::CandleBlock => !flag(st, "lit") && !flag(st, "waterlogged"),
                    C::CandleCakeBlock => !flag(st, "lit"),
                    _ => false,
                };
                let snd = if steel { "item.flintandsteel.use" } else { "item.firecharge.use" };
                if can_light {
                    let pitch = self.rand_pitch(g, dim, 0.8, 0.4);
                    self.block_sound(g, dim, pos, snd, 1.0, pitch, if steel { Some(eid) } else { None });
                    self.set_state(g, dim, interner, pos, setb(st, "lit", true), 11);
                    g.block_event(dim, Event::BlockChange, pos, eid);
                } else {
                    let d = self.player_dir(g, eid);
                    let w = g.world_for_mut(dim);
                    if !blocks::is_air(w.get_block(relative)) {
                        return Use::Fail;
                    }
                    let fire = behavior::fire_state(w, relative);
                    let portal = !dim.is_end()
                        && Dir::ALL.iter().any(|&n| name_of(w.get_block(rel(relative, n))) == "obsidian")
                        && behavior::PortalShape::find_empty(w, relative, d.ccw().axis() == 0).is_some();
                    if !behavior::can_survive(w, relative, fire) && !portal {
                        return Use::Fail;
                    }
                    if !self.may_light(g, dim, relative, atomic_plugin_api::FireCause::Player, Some(eid)) {
                        return Use::Fail;
                    }
                    let pitch = self.rand_pitch(g, dim, 0.8, 0.4);
                    self.block_sound(g, dim, relative, snd, 1.0, pitch, if steel { Some(eid) } else { None });
                    self.set_state(g, dim, interner, relative, fire, 11);
                    // A fire charge has it where it goes out, steel where it is struck.
                    g.block_event(dim, Event::BlockPlace, if steel { pos } else { relative }, eid);
                }
                if steel {
                    self.hurt_hand(g, eid, hand, 1);
                } else {
                    self.consume_hand(g, eid, hand);
                }
                Use::Success
            }
            "end_crystal" => {
                if !matches!(name, "obsidian" | "bedrock") || !blocks::is_air(g.world_for_mut(dim).get_block(above)) {
                    return Use::Fail;
                }
                let (x, y, z) = (above.x as f64, above.y as f64, above.z as f64);
                if self.any_entity_in(g, dim, &Aabb { min: [x, y, z], max: [x + 1.0, y + 2.0, z + 1.0] }) {
                    return Use::Fail;
                }
                let mut nbt = Compound::new();
                nbt.put("ShowBottom", Tag::Byte(0));
                self.summon_entity(g, dim, "end_crystal", (x + 0.5, y, z + 0.5), &nbt);
                g.block_event(dim, Event::EntityPlace, above, eid);
                self.crystal_placed(g, dim, above);
                self.consume_hand(g, eid, hand);
                Use::Success
            }
            "armor_stand" => {
                if c.face == Dir::Down {
                    return Use::Fail;
                }
                let p = self.place_ctx(g, c, iname).pos;
                let (x, y, z) = (p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5);
                let bb = Aabb::of_entity(x, y, z, 0.5, 1.975);
                if !physics::block_collisions(g.world_for_mut(dim), &bb).iter().all(|b| !b.intersects(&bb)) || self.any_entity_in(g, dim, &bb) {
                    return Use::Fail;
                }
                let yaw = g.players.get(&eid).map_or(0.0, |p| p.yaw);
                let wrapped = (yaw - 180.0 + 180.0).rem_euclid(360.0) - 180.0;
                let f = ((wrapped + 22.5) / 45.0).floor() * 45.0;
                let mut nbt = Compound::new();
                nbt.put("Rotation", Tag::List(vec![Tag::Float(f), Tag::Float(0.0)]));
                let before = self.alloc_entity_id();
                self.summon_entity(g, dim, "armor_stand", (x, y, z), &nbt);
                self.dress_entity(g, before + 1, &stack, Some(eid));
                g.play_sound(dim, (x, y, z), "entity.armor_stand.place", SOUND_BLOCKS, 0.75, 0.8, None, self.compression);
                g.game_event(dim, Event::EntityPlace, [x, y, z], eid, 0);
                self.consume_hand(g, eid, hand);
                Use::Success
            }
            "lead" => {
                if self.tie_to_fence(g, eid, pos) {
                    g.block_event(dim, Event::BlockAttach, pos, eid);
                    Use::Success
                } else {
                    Use::Pass
                }
            }
            "painting" => {
                if c.face.offset().1 != 0 {
                    return Use::Fail;
                }
                let before = self.alloc_entity_id();
                let own = stack.extra().and_then(|x| x.components.iter().find(|c| &*c.0 == "painting/variant").map(|c| c.1.trim_matches('"').to_string()));
                if !self.hang_painting(g, dim, pos, c.face, own.as_deref()) {
                    return Use::Consume;
                }
                self.dress_entity(g, before + 1, &stack, Some(eid));
                g.block_event(dim, Event::EntityPlace, relative, eid);
                self.consume_hand(g, eid, hand);
                Use::Success
            }
            "item_frame" | "glow_item_frame" => {
                let p = relative;
                let (dx, dy, dz) = c.face.offset();
                let off = 0.46875;
                let at = (p.x as f64 + 0.5 - dx as f64 * off, p.y as f64 + 0.5 - dy as f64 * off, p.z as f64 + 0.5 - dz as f64 * off);
                // ItemFrame.survives
                if !self.hanging_fits(g, dim, at.into(), c.face, None, None) {
                    return Use::Consume;
                }
                let mut nbt = Compound::new();
                nbt.put("Facing", Tag::Byte(c.face as i8));
                nbt.put("block_pos", Tag::IntArray(vec![p.x, p.y, p.z]));
                let before = self.alloc_entity_id();
                self.summon_entity(g, dim, iname, at, &nbt);
                self.dress_entity(g, before + 1, &stack, Some(eid));
                g.play_sound(dim, at, &format!("entity.{iname}.place"), 6, 1.0, 1.0, None, self.compression);
                g.game_event(dim, Event::EntityPlace, at.into(), eid, 0);
                self.consume_hand(g, eid, hand);
                Use::Success
            }
            "minecart" | "chest_minecart" | "furnace_minecart" | "hopper_minecart" | "tnt_minecart" | "command_block_minecart" => {
                if !atomic_world::rails::is_rail(st) {
                    return Use::Fail;
                }
                let d = if prop(st, "shape").is_some_and(|s| s.starts_with("ascending")) { 0.5 } else { 0.0 };
                let before = self.alloc_entity_id();
                self.summon_entity(g, dim, iname, (pos.x as f64 + 0.5, pos.y as f64 + 0.0625 + d, pos.z as f64 + 0.5), &Compound::new());
                self.dress_entity(g, before + 1, &stack, Some(eid));
                let below = g.world_for_mut(dim).get_block(rel(pos, Dir::Down));
                g.game_event(dim, Event::EntityPlace, super::sculk::mid(pos), eid, below);
                self.consume_hand(g, eid, hand);
                Use::Success
            }
            "shears" => {
                if atomic_world::random_tick::growing_head(st).is_some() && int(st, "age") < 25 {
                    self.block_sound(g, dim, pos, "block.growing_plant.crop", 1.0, 1.0, Some(eid));
                    self.set_state(g, dim, interner, pos, with(st, "age", "25"), 3);
                    g.block_event(dim, Event::BlockChange, pos, eid);
                    self.hurt_hand(g, eid, hand, 1);
                    return Use::Success;
                }
                Use::Pass
            }
            "potion" => {
                let convertible = atomic_data::BLOCK_TAG_NAMES
                    .iter()
                    .find(|(n, _)| *n == "convertable_to_mud")
                    .is_some_and(|&(_, t)| atomic_data::block_has_tag(t, atomic_data::state_to_block_id(st)));
                if c.face == Dir::Down || !convertible || !stack.potion().is_some_and(is_water_potion) {
                    return Use::Pass;
                }
                self.block_sound(g, dim, pos, "entity.generic.splash", 1.0, 1.0, None);
                self.fill_result(g, eid, hand, item("glass_bottle", 1));
                self.block_sound(g, dim, pos, "item.bottle.empty", 1.0, 1.0, None);
                g.block_event(dim, Event::FluidPlace, pos, -1);
                self.set_state(g, dim, interner, pos, dflt("mud"), 3);
                Use::Success
            }
            "filled_map" if atomic_world::vredstone::tagged(st, "banners") => {
                if self.mark_banner(g, &stack, dim, pos) { Use::Success } else { Use::Fail }
            }
            "ender_eye" => {
                if name != "end_portal_frame" || flag(st, "eye") {
                    return Use::Pass;
                }
                self.world_act(g, dim, interner, |w, cx| {
                    eng::set_block(w, cx, pos, setb(st, "eye", true), 2, UPDATE_LIMIT);
                    let b = atomic_data::state_to_block_id(st);
                    eng::update_neighbour_for_output_signal(w, cx, pos, b);
                });
                self.consume_hand(g, eid, hand);
                g.level_event(dim, 1503, pos, 0, false, self.compression);
                if let Some(corner) = end_portal_corner(g.world_for_mut(dim), pos) {
                    for x in 0..3 {
                        for z in 0..3 {
                            self.set_state(g, dim, interner, BlockPos::new(corner.x + x, corner.y, corner.z + z), dflt("end_portal"), 2);
                        }
                    }
                    g.global_event(dim, 1038, [(corner.x + 1) as f64, corner.y as f64, (corner.z + 1) as f64], self.compression);
                }
                Use::Success
            }
            n if n.ends_with("_spawn_egg") => {
                let p = if atomic_data::collision_boxes(st).is_empty() { pos } else { relative };
                let own = super::be_nbt::egg_kind(&stack);
                let etype = own.as_deref().unwrap_or(n.trim_end_matches("_spawn_egg"));
                if matches!(name, "spawner" | "trial_spawner") {
                    if name == "spawner" {
                        self.set_spawner(g, dim, pos, etype);
                    } else {
                        self.set_trial_spawner(g, dim, pos, etype);
                    }
                    g.block_event(dim, Event::BlockChange, pos, eid);
                    self.consume_hand(g, eid, hand);
                    return Use::Success;
                }
                // EntityType.getYOffset: rest on the shapes below when placed on top of a block
                let mut y = p.y as f64;
                if p != pos && c.face == Dir::Up {
                    let q = Aabb { min: [p.x as f64, p.y as f64 - 1.0, p.z as f64], max: [p.x as f64 + 1.0, p.y as f64 + 1.0, p.z as f64 + 1.0] };
                    let top = physics::block_collisions(g.world_for_mut(dim), &q).iter().map(|b| b.max[1]).fold(f64::MIN, f64::max);
                    if top > p.y as f64 - 1.0 {
                        y = y.min(top.max(p.y as f64 - 1.0)).min(p.y as f64);
                    }
                }
                if let Some(id) = self.spawn_from_item(g, dim, etype, (p.x as f64 + 0.5, y, p.z as f64 + 0.5), &Compound::new()) {
                    self.dress_entity(g, id, &stack, Some(eid));
                }
                g.block_event(dim, Event::EntityPlace, pos, eid);
                self.consume_hand(g, eid, hand);
                Use::Success
            }
            "lily_pad" | "frogspawn" => Use::Pass,
            _ => {
                let Some(default) = blocks::item_to_placed_block(stack.item_id) else { return Use::Pass };
                if matches!(iname, "water_bucket" | "lava_bucket") {
                    return Use::Pass;
                }
                self.place_block_item(g, c, default, iname, interner)
            }
        }
    }

    fn pop_resource_from_face(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, face: Dir, s: ItemStack) {
        if !g.rules(dim).get_bool(super::gamerules::rule::DO_TILE_DROPS) {
            return;
        }
        let (dx, dy, dz) = face.offset();
        self.spawn_dropped_item_locked(
            g,
            dim,
            s,
            pos.x as f64 + 0.5 + dx as f64 * 0.625,
            pos.y as f64 + 0.5 + dy as f64 * 0.625 - 0.125,
            pos.z as f64 + 0.5 + dz as f64 * 0.625,
        );
    }

    /// `BlockItem.useOn` -> `place`, block entity data and placement sound.
    fn place_block_item(&self, g: &mut TenantInner, c: &Click, default: u16, iname: &'static str, interner: &SectionInterner) -> Use {
        let (dim, eid, hand) = (c.dim, c.eid, c.hand);
        if matches!(iname, "command_block" | "chain_command_block" | "repeating_command_block" | "structure_block" | "jigsaw" | "test_block" | "test_instance_block")
            && !Self::creative(g, eid)
        {
            return Use::Fail;
        }
        let stack = self.hand_item(g, eid, hand);
        let ctx = self.place_ctx(g, c, iname);
        // Entity checks need the tenant while the world is borrowed: evaluate per candidate.
        let blockers: Vec<Aabb> = self.blocking_boxes(g, dim);
        let free = move |p: BlockPos, st: u16| {
            physics::collision_boxes_at(st, p).at(p).all(|b| !blockers.iter().any(|e| e.intersects(&b)))
        };
        if crate::plugins::listens(g, atomic_plugin_api::EventKind::BlockPlace, atomic_plugin_api::Phase::Before) {
            // Go as far as the last check before the block is there, and ask about what would be.
            let planned = std::cell::Cell::new(None);
            let look = |p: BlockPos, st: u16| {
                planned.set(free(p, st).then_some((p, st)));
                false
            };
            self.world_act(g, dim, interner, |w, cx| placement::place(w, cx, &ctx, default, &look));
            if let Some((p, _)) = planned.get().filter(|(p, st)| !self.may_place(g, eid, *p, *st, hand)) {
                g.undo_on_client(eid, p, hand, self.compression);
                return Use::Fail;
            }
        }
        let Some((pos, st)) = self.world_act(g, dim, interner, |w, cx| placement::place(w, cx, &ctx, default, &free)) else {
            return Use::Fail;
        };
        self.placed(g, eid, pos, hand);
        let snd = atomic_data::sound_type(st);
        let place = if iname == "powder_snow_bucket" { "item.bucket.empty_powder_snow" } else { snd.place };
        self.block_sound(g, dim, pos, place, (snd.volume + 1.0) / 2.0, snd.pitch * 0.8, Some(eid));
        g.game_event(dim, Event::BlockPlace, super::sculk::mid(pos), eid, st);
        let st = self.state_from_stack(g, dim, pos, st, &stack, interner);
        self.placed_block_entity(g, dim, pos, st, &stack, Some(eid));
        self.criterion_block(g, eid, "placed_block", pos, stack);
        if iname == "powder_snow_bucket" {
            if !Self::creative(g, eid) {
                self.set_hand_item(g, eid, hand, item("bucket", 1));
            }
        } else {
            self.consume_hand(g, eid, hand);
        }
        if is_instance(st, C::CommandBlock) {
            self.command_block_placed(g, dim, pos, interner);
        }
        if iname == "wither_skeleton_skull" {
            self.build_wither(g, dim, pos);
        }
        if is_instance(st, C::SignBlock) {
            self.open_sign_editor(g, &Click { pos, ..*c });
        }
        Use::Success
    }

    pub(crate) fn blocking_boxes(&self, g: &TenantInner, dim: Dimension) -> Vec<Aabb> {
        let dims = |t: u16| atomic_data::entity_def(t).map_or((0.6, 1.8), |d| (d.width as f64, d.height as f64));
        let mut v = Vec::new();
        for p in g.players.values() {
            if p.dimension == dim && p.gamemode != 3 && p.vitals.health > 0.0 {
                v.push(Aabb::of_entity(p.x, p.y, p.z, 0.6, if p.pose == 5 { 1.5 } else { 1.8 }));
            }
        }
        for m in g.mobs.iter().filter(|m| m.dimension == dim) {
            let (w, h) = dims(m.entity_type_id);
            v.push(Aabb::of_entity(m.x, m.y, m.z, w, h));
        }
        for m in g.vehicles.iter().filter(|m| m.dimension == dim) {
            let (w, h) = dims(m.entity_type_id);
            v.push(Aabb::of_entity(m.x, m.y, m.z, w, h));
        }
        for m in g.generic_entities.iter().filter(|m| m.dimension == dim) {
            // Entity.blocksBuilding: end crystals and minecarts
            if atomic_data::entity_def(m.entity_type_id).is_some_and(|d| d.name == "end_crystal") {
                let (w, h) = dims(m.entity_type_id);
                v.push(Aabb::of_entity(m.x, m.y, m.z, w, h));
            }
        }
        v.extend(g.primed_tnts.iter().filter(|t| t.dimension == dim).map(|t| Aabb::of_entity(t.x, t.y, t.z, 0.98, 0.98)));
        v.extend(g.falling_blocks.iter().filter(|t| t.dimension == dim).map(|t| Aabb::of_entity(t.x, t.y, t.z, 0.98, 0.98)));
        v
    }

    // -----------------------------------------------------------------------------------------
    // Item.use with a block raycast (buckets, boats, lily pads)
    // -----------------------------------------------------------------------------------------

    /// `Item.getPlayerPOVHitResult`.
    pub(crate) fn player_pick(&self, g: &mut TenantInner, eid: i32, fluid: ClipFluid) -> Option<physics::BlockHit> {
        let p = g.players.get(&eid)?;
        let eye = match p.pose {
            5 => 1.27,
            1 | 3 | 4 => 0.4,
            _ => 1.62,
        };
        let range = super::living::player_attribute(p, "block_interaction_range");
        let from = [p.x, p.y + eye, p.z];
        // Entity.calculateViewVector
        let (f, f1) = (p.pitch.to_radians(), (-p.yaw).to_radians());
        let (cy, sy, cp, sp) = (f1.cos(), f1.sin(), f.cos(), f.sin());
        let v = [(sy * cp) as f64, -sp as f64, (cy * cp) as f64];
        let to = [from[0] + v[0] * range, from[1] + v[1] * range, from[2] + v[2] * range];
        let dim = p.dimension;
        physics::clip_outline(g.world_for_mut(dim), from, to, fluid)
    }

    /// `Item.use` of the raycasting items. `None` when the item is not one of them.
    pub(crate) fn item_use_raycast(&self, g: &mut TenantInner, eid: i32, hand: u8, interner: &SectionInterner) -> Option<Use> {
        let stack = self.hand_item(g, eid, hand);
        let iname = item_name(&stack);
        let dim = g.players.get(&eid)?.dimension;
        match iname {
            "bucket" => Some(self.use_empty_bucket(g, eid, hand, dim, interner)),
            "water_bucket" | "lava_bucket" => Some(self.use_full_bucket(g, eid, hand, dim, iname, None, interner)),
            n if n.ends_with("_bucket") && !matches!(n, "milk_bucket" | "powder_snow_bucket") => {
                Some(self.use_full_bucket(g, eid, hand, dim, "water_bucket", Some(n.trim_end_matches("_bucket")), interner))
            }
            "lily_pad" | "frogspawn" => {
                let Some(h) = self.player_pick(g, eid, ClipFluid::SourceOnly) else { return Some(Use::Fail) };
                let c = Click { eid, hand, dim, pos: rel(h.pos, Dir::Up), face: dir_of(h.face as i32), loc: h.loc, inside: false };
                Some(self.place_block_item(g, &c, dflt(iname), iname, interner))
            }
            "carrot_on_a_stick" | "warped_fungus_on_a_stick" => {
                // FoodOnAStickItem.use
                let (kind, wear) = if iname.starts_with("carrot") { ("pig", 7) } else { ("strider", 1) };
                let mount = g.vehicle_of(eid).filter(|v| g.driver(*v) == Some(eid)).and_then(|v| crate::mob::index_of(g, v));
                let mut r = crate::mob::Rng(g.world_for_mut(dim).rand_u64() | 1);
                let runs = mount.is_some_and(|i| g.mobs[i].def().name == kind && crate::mob::steered::boost(&mut g.mobs[i], &mut r));
                if !runs {
                    self.award_used(g, eid, &item(iname, 1));
                    return Some(Use::Pass);
                }
                let had = self.hand_item(g, eid, hand);
                self.hurt_hand(g, eid, hand, wear);
                if self.hand_item(g, eid, hand).is_empty() {
                    // hurtAndConvertOnBreak
                    let mut rod = ItemStack { item_id: item("fishing_rod", 1).item_id, ..had };
                    rod.damage = 0;
                    self.set_hand_item(g, eid, hand, rod);
                }
                Some(Use::Success)
            }
            "glass_bottle" => {
                if self.bottles_breath(g, eid) {
                    self.award_used(g, eid, &item("glass_bottle", 1));
                    self.fill_result(g, eid, hand, item("dragon_breath", 1));
                    return Some(Use::Success);
                }
                let Some(h) = self.player_pick(g, eid, ClipFluid::SourceOnly) else { return Some(Use::Pass) };
                let f = Fluid::of(g.world_for_mut(dim).get_block(h.pos));
                if f.kind != fluids::WATER || !g.may_interact(eid, dim, h.pos) {
                    return Some(Use::Pass);
                }
                let at = g.players.get(&eid).map(|p| (p.x, p.y, p.z)).unwrap_or_default();
                g.play_sound(dim, at, "item.bottle.fill", 6, 1.0, 1.0, Some(eid), self.compression);
                g.block_event(dim, Event::FluidPickup, h.pos, eid);
                let mut bottle = item("potion", 1);
                bottle.set_potion(water_potion_id());
                self.fill_result(g, eid, hand, bottle);
                Some(Use::Success)
            }
            n if n.ends_with("_boat") || n.ends_with("_raft") => {
                let Some(h) = self.player_pick(g, eid, ClipFluid::Any) else { return Some(Use::Pass) };
                let bb = Aabb::of_entity(h.loc[0], h.loc[1], h.loc[2], 1.375, 0.5625);
                if physics::block_collisions(g.world_for_mut(dim), &bb).iter().any(|b| b.intersects(&bb)) {
                    return Some(Use::Fail);
                }
                let yaw = g.players.get(&eid).map_or(0.0, |p| p.yaw);
                let mut nbt = Compound::new();
                nbt.put("Rotation", Tag::List(vec![Tag::Float(yaw), Tag::Float(0.0)]));
                let before = self.alloc_entity_id();
                self.summon_entity(g, dim, n, (h.loc[0], h.loc[1], h.loc[2]), &nbt);
                let s = self.hand_item(g, eid, hand);
                self.dress_entity(g, before + 1, &s, Some(eid));
                g.game_event(dim, Event::EntityPlace, h.loc, eid, 0);
                self.consume_hand(g, eid, hand);
                Some(Use::Success)
            }
            _ => None,
        }
    }

    /// `BucketItem.use` with an empty bucket: `BucketPickup.pickupBlock`.
    fn use_empty_bucket(&self, g: &mut TenantInner, eid: i32, hand: u8, dim: Dimension, interner: &SectionInterner) -> Use {
        let Some(h) = self.player_pick(g, eid, ClipFluid::SourceOnly) else { return Use::Pass };
        let pos = h.pos;
        if !g.may_interact(eid, dim, pos) {
            return Use::Fail;
        }
        let st = g.world_for_mut(dim).get_block(pos);
        let fills = Fluid::of(st).source || block_class(st) == C::PowderSnowBlock;
        if fills && !self.may_break(g, eid, pos, st) {
            g.undo_on_client(eid, pos, hand, self.compression);
            return Use::Fail;
        }
        if fills {
            self.broke(g, eid, pos, st);
        }
        let (filled, snd) = match block_class(st) {
            C::LiquidBlock if Fluid::of(st).source => {
                let water = Fluid::of(st).kind == fluids::WATER;
                self.set_state(g, dim, interner, pos, blocks::AIR, 11);
                if water {
                    ("water_bucket", "item.bucket.fill")
                } else {
                    ("lava_bucket", "item.bucket.fill_lava")
                }
            }
            C::BubbleColumnBlock => {
                self.set_state(g, dim, interner, pos, blocks::AIR, 11);
                ("water_bucket", "item.bucket.fill")
            }
            C::PowderSnowBlock => {
                self.set_state(g, dim, interner, pos, blocks::AIR, 11);
                g.level_event(dim, 2001, pos, st as i32, false, self.compression);
                ("powder_snow_bucket", "item.bucket.fill_powder_snow")
            }
            C::BarrierBlock if !Self::creative(g, eid) => return Use::Fail,
            _ if atomic_data::is_waterlogged(st) => {
                let ns = setb(st, "waterlogged", false);
                self.set_state(g, dim, interner, pos, ns, 3);
                if !behavior::can_survive(g.world_for_mut(dim), pos, ns) {
                    self.world_act(g, dim, interner, |w, cx| eng::destroy_block(w, cx, pos, true, UPDATE_LIMIT));
                }
                ("water_bucket", "item.bucket.fill")
            }
            _ => return Use::Fail,
        };
        let at = g.players.get(&eid).map(|p| (p.x, p.y, p.z)).unwrap_or_default();
        g.play_sound(dim, at, snd, 6, 1.0, 1.0, Some(eid), self.compression);
        g.block_event(dim, Event::FluidPickup, pos, eid);
        self.criterion_item(g, eid, "filled_bucket", &item(filled, 1));
        self.fill_result(g, eid, hand, item(filled, 1));
        Use::Success
    }

    /// `BucketItem.use` with a filled bucket (`emptyContents`); `mob` for fish buckets.
    #[allow(clippy::too_many_arguments)]
    fn use_full_bucket(&self, g: &mut TenantInner, eid: i32, hand: u8, dim: Dimension, kind: &str, mob: Option<&str>, interner: &SectionInterner) -> Use {
        let Some(h) = self.player_pick(g, eid, ClipFluid::None) else { return Use::Pass };
        if !g.may_interact(eid, dim, h.pos) {
            return Use::Fail;
        }
        let water = kind == "water_bucket";
        let hit = g.world_for_mut(dim).get_block(h.pos);
        let side = rel(h.pos, dir_of(h.face as i32));
        let first = if water && fluids::is_container(hit) { h.pos } else { side };
        let mut done = None;
        for p in [first, side] {
            let st = g.world_for_mut(dim).get_block(p);
            let fluid_kind = if water { fluids::WATER } else { fluids::LAVA };
            // canBeReplaced(Fluid): replaceable or not solid
            let replaceable = atomic_data::state_bits::replaceable(st) || !atomic_data::state_bits::legacy_solid(st);
            let replaceable = replaceable && !matches!(block_class(st), C::EndPortalBlock | C::EndGatewayBlock);
            let container = fluids::is_container(st);
            let ok = blocks::is_air(st) || replaceable || (container && fluids::container_can_place(st, fluid_kind, true));
            if !ok {
                continue;
            }
            if !self.may_place(g, eid, p, if water { blocks::WATER } else { blocks::LAVA }, hand) {
                g.undo_on_client(eid, p, hand, self.compression);
                return Use::Fail;
            }
            self.placed(g, eid, p, hand);
            if dim.is_nether() && water {
                self.block_sound(g, dim, p, "block.fire.extinguish", 0.5, 2.6, Some(eid));
            } else if container && water {
                self.world_act(g, dim, interner, |w, cx| {
                    fluids::container_place(w, cx, p, st, Fluid { kind: fluids::WATER, amount: 8, source: true, falling: false })
                });
                self.block_sound(g, dim, p, "item.bucket.empty", 1.0, 1.0, Some(eid));
            } else {
                let liquid = if water { blocks::WATER } else { blocks::LAVA };
                let placed = self.world_act(g, dim, interner, |w, cx| {
                    if replaceable && block_class(st) != C::LiquidBlock && !blocks::is_air(st) {
                        eng::destroy_block(w, cx, p, true, UPDATE_LIMIT);
                    }
                    eng::set_block(w, cx, p, liquid, 11, UPDATE_LIMIT)
                });
                if !placed && !Fluid::of(st).source {
                    return Use::Fail;
                }
                self.block_sound(g, dim, p, if water { "item.bucket.empty" } else { "item.bucket.empty_lava" }, 1.0, 1.0, Some(eid));
            }
            if !dim.is_nether() || !water {
                g.block_event(dim, Event::FluidPlace, p, eid);
            }
            done = Some(p);
            break;
        }
        let Some(p) = done else { return Use::Fail };
        if let Some(m) = mob {
            let nbt = super::components::unbucketed(m, &self.hand_item(g, eid, hand));
            self.spawn_from_item(g, dim, m, (p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5), &nbt);
            g.block_event(dim, Event::EntityPlace, p, eid);
        }
        if !Self::creative(g, eid) {
            self.fill_result(g, eid, hand, item("bucket", 1));
        }
        Use::Success
    }

    /// Whole `ServerPlayerGameMode.useItemOn` apart from container menus, which `open_menu`
    /// provides (true when it opened one).
    pub(crate) fn use_item_on(
        &self,
        g: &mut TenantInner,
        c: &Click,
        interner: &SectionInterner,
        open_menu: &mut dyn FnMut(&mut TenantInner) -> bool,
    ) -> Use {
        let Some(p) = g.players.get(&c.eid) else { return Use::Pass };
        if p.gamemode == 3 {
            open_menu(g);
            return Use::Pass;
        }
        if !self.may_use_block(g, c.eid, c.pos, c.hand) {
            g.undo_on_client(c.eid, c.pos, c.hand, self.compression);
            return Use::Fail;
        }
        let r = self.use_item_on_allowed(g, c, interner, open_menu);
        if r.consumes() {
            let item = self.hand_item(g, c.eid, c.hand);
            self.used_a_block(g, c.eid, c.pos, c.hand, &item);
        }
        r
    }

    fn use_item_on_allowed(
        &self,
        g: &mut TenantInner,
        c: &Click,
        interner: &SectionInterner,
        open_menu: &mut dyn FnMut(&mut TenantInner) -> bool,
    ) -> Use {
        let Some(sneak) = g.players.get(&c.eid).map(|p| p.vitals.is_sneaking) else { return Use::Pass };
        let stack = self.hand_item(g, c.eid, c.hand);
        let holding = !self.hand_item(g, c.eid, 0).is_empty() || !self.hand_item(g, c.eid, 1).is_empty();
        if !(sneak && holding) {
            let block = name_of(g.world_for_mut(c.dim).get_block(c.pos));
            let r = self.block_use_item_on(g, c, interner);
            if r.consumes() {
                if r == Use::Success {
                    self.used_on_block(g, c.eid, block, &stack);
                }
                self.criterion_block(g, c.eid, "item_used_on_block", c.pos, stack);
                return r;
            }
            if r == Use::TryEmpty && c.hand == 0 {
                if open_menu(g) {
                    return Use::Success;
                }
                let r = self.block_use_without_item(g, c, interner);
                if r.consumes() {
                    if r == Use::Success {
                        self.used_block(g, c.eid, block);
                    }
                    return r;
                }
            }
        }
        if stack.is_empty() || g.cools_down(c.eid, &stack) {
            return Use::Pass;
        }
        let r = self.item_use_on(g, c, interner);
        if r.consumes() {
            if r == Use::Success {
                self.award_used(g, c.eid, &stack);
            }
            self.criterion_block(g, c.eid, "item_used_on_block", c.pos, stack);
        }
        r
    }
}

/// `ChiseledBookShelfBlock.getHitSlot`.
fn bookshelf_slot(c: &Click, st: u16) -> Option<usize> {
    let f = prop(st, "facing").and_then(Dir::from_name)?;
    if f != c.face {
        return None;
    }
    let (x, y, z) = (c.loc[0] - c.pos.x as f64, c.loc[1] - c.pos.y as f64, c.loc[2] - c.pos.z as f64);
    let u = match f {
        Dir::North => 1.0 - x,
        Dir::South => x,
        Dir::West => z,
        _ => 1.0 - z,
    };
    let row = if y >= 0.5 { 0 } else { 1 };
    let col = if u < 0.375 {
        0
    } else if u < 0.6875 {
        1
    } else {
        2
    };
    Some(row * 3 + col)
}

fn water_potion_id() -> Option<u8> {
    atomic_data::POTIONS.iter().position(|p| p.name == "water").map(|i| i as u8)
}

fn is_water_potion(id: u8) -> bool {
    atomic_data::POTIONS.get(id as usize).is_some_and(|p| p.name == "water")
}

/// `EndPortalFrameBlock.getOrCreatePortalShape` match: the north-west corner of the 3x3
/// interior when all 12 frames around it hold eyes and face inward.
fn end_portal_corner(w: &mut TenantWorld, pos: BlockPos) -> Option<BlockPos> {
    let frame = |w: &TenantWorld, x: i32, z: i32, f: &str| {
        let s = w.get_block(BlockPos::new(x, pos.y, z));
        name_of(s) == "end_portal_frame" && flag(s, "eye") && prop(s, "facing") == Some(f)
    };
    for cx in pos.x - 3..=pos.x + 1 {
        for cz in pos.z - 3..=pos.z + 1 {
            let ok = (0..3).all(|i| {
                frame(w, cx + i, cz - 1, "south") && frame(w, cx + i, cz + 3, "north") && frame(w, cx - 1, cz + i, "east") && frame(w, cx + 3, cz + i, "west")
            });
            if ok {
                return Some(BlockPos::new(cx, pos.y, cz));
            }
        }
    }
    None
}
