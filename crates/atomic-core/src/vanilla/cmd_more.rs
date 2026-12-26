//! `/item`, `/enchant`, `/fillbiome`, `/spectate`, `/transfer`, `/schedule`, `/function`, `/return`,
//! `/datapack`, `/reload`, `/save-*` and the lists of banned addresses.

use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::section::{SectionBiomes, SectionInterner};
use atomic_world::worldgen::biome::{biome_id, biome_name};
use atomic_world::{loot, ChunkPos, Dimension};

use super::args::{parse_block_pos, Source};
use super::cmd_admin::format_list;
use super::cmd_entity::Want;
use super::cmd_items::{item_display, parse_item_arg};
use super::commands::syntax_error;
use super::gamerules::GameRules;
use super::selector::EntityKind;
use crate::tenant::{TenantInner, TenantRuntime};

type R = Result<(), Text>;

fn tr(key: &str, args: Vec<Text>) -> Text {
    Text::tr(format!("commands.{key}"), args)
}

fn n(v: impl atomic_protocol::text::Arg) -> Text {
    v.text()
}

fn unknown() -> Text {
    Text::tr("command.unknown.command", vec![])
}

fn at(p: BlockPos) -> Vec<Text> {
    vec![n(p.x), n(p.y), n(p.z)]
}

/// `Component.getString` of an item's name.
pub fn plain_name(s: &ItemStack) -> String {
    if let Some(c) = s.custom_name() {
        return shown_name(&c).to_plain();
    }
    let name = atomic_protocol::items::item_name(s.item_id);
    atomic_world::vdata::require("item_names")[name].as_str().unwrap_or(name).to_string()
}

/// A way to the one that sends a waypoint.
fn transmitter(g: &TenantInner, eid: i32) -> Option<Text> {
    let v = g.entity_view(eid)?;
    let (x, y, z) = (v.pos.0.floor() as i32, v.pos.1.floor() as i32, v.pos.2.floor() as i32);
    let color = g.players.get(&eid).and_then(|p| p.locator.as_ref()).and_then(|i| i.0).unwrap_or(0xFFFFFF);
    Some(
        v.holder_display()
            .suggest(&format!("/execute in {} run tp @s {x} {y} {z}", v.dim.registry_name()))
            .hover_text(&Text::tr("chat.coordinates.tooltip", vec![]))
            .color(&format!("#{:06X}", color & 0xFFFFFF)),
    )
}

/// The component a custom name was written as.
pub fn shown_name(c: &str) -> Text {
    super::server_state::component(&super::server_state::name_tag(c))
}

/// `SlotRanges.nameToIds`
pub fn slot_ids(name: &str) -> Vec<i32> {
    let (group, one) = name.split_once('.').unwrap_or((name, ""));
    let range = |from: i32, len: i32| match one {
        "*" => (from..from + len).collect(),
        i => i.parse::<i32>().ok().filter(|i| (0..len).contains(i)).map(|i| from + i).into_iter().collect(),
    };
    match (group, one) {
        ("contents", _) => vec![0],
        ("container", _) => range(0, 54),
        ("hotbar", _) => range(0, 9),
        ("inventory", _) => range(9, 27),
        ("enderchest", _) => range(200, 27),
        ("villager", _) => range(300, 8),
        ("horse", "chest") | ("player", "cursor") => vec![499],
        ("horse", _) => range(500, 15),
        ("player", c) => c.strip_prefix("crafting.").and_then(|i| i.parse::<i32>().ok()).filter(|i| (0..4).contains(i)).map(|i| 500 + i).into_iter().collect(),
        ("weapon", "" | "mainhand") => vec![98],
        ("weapon", "offhand") => vec![99],
        ("weapon", _) => vec![98, 99],
        ("armor", "feet") => vec![100],
        ("armor", "legs") => vec![101],
        ("armor", "chest") => vec![102],
        ("armor", "head") => vec![103],
        ("armor", "body") => vec![105],
        ("armor", _) => vec![103, 102, 101, 100, 105],
        ("saddle", _) => vec![106],
        _ => Vec::new(),
    }
}

/// Where things that show an item keep it.
fn shown_in(kind: &str) -> Option<&'static str> {
    match kind {
        "item_frame" | "glow_item_frame" => Some("Item"),
        "item_display" => Some("item"),
        _ => None,
    }
}

/// Index of an equipment slot in `Subject::gear`.
fn worn(slot: i32) -> Option<usize> {
    match slot {
        98 | 99 => Some(slot as usize - 98),
        100..=103 => Some(slot as usize - 98),
        105 | 106 => Some(slot as usize - 99),
        _ => None,
    }
}

/// `getEquipmentSlotForItem` for the slots that only take what belongs there.
fn fits(slot: i32, s: &ItemStack) -> bool {
    let want = match slot {
        100 => 2,
        101 => 3,
        102 => 4,
        105 => 6,
        106 => 7,
        _ => return true,
    };
    s.is_empty() || super::traits::equippable(s).is_some_and(|e| e.slot == want)
}

impl TenantInner {
    /// `Entity.getSlot(slot).get()`
    pub fn slot(&self, eid: i32, slot: i32) -> Option<ItemStack> {
        if let Some(p) = self.players.get(&eid) {
            let i = &p.inventory;
            return Some(match slot {
                0..=8 => i.slots[36 + slot as usize],
                9..=35 => i.slots[slot as usize],
                200..=226 => i.ender_chest[slot as usize - 200],
                499 => i.cursor,
                500..=503 => i.slots[slot as usize - 499],
                98 => i.slots[36 + p.held_slot as usize % 9],
                99 => i.slots[45],
                100..=103 => i.slots[108 - slot as usize],
                105 | 106 => ItemStack::EMPTY,
                _ => return None,
            });
        }
        if let Some(m) = self.mobs.iter().find(|m| m.entity_id == eid) {
            if let Some(k) = worn(slot) {
                return Some(m.equipment.as_ref().map_or(ItemStack::EMPTY, |e| e[k]));
            }
            let v = super::villager::villager(m);
            return v.filter(|_| (300..308).contains(&slot)).map(|v| v.inventory.get(slot as usize - 300).copied().unwrap_or(ItemStack::EMPTY));
        }
        if let Some(i) = self.dropped_items.iter().find(|i| i.entity_id == eid) {
            return (slot == 0).then_some(i.item);
        }
        if let Some((e, k)) = self.generic_entities.iter().find(|i| i.entity_id == eid).and_then(|e| Some((e, shown_in(e.kind())?))) {
            let s = e.nbt.as_ref().and_then(|n| n.get(k)).and_then(super::nbt::Tag::as_compound).and_then(super::cmd_data::item_from_nbt);
            return (slot == 0).then_some(s.unwrap_or(ItemStack::EMPTY));
        }
        let v = self.vehicles.iter().find(|v| v.entity_id == eid)?;
        let len = if v.kind == crate::mob_ai::VehicleKind::HopperMinecart { 5 } else { 27 };
        v.container.as_ref()?.get(..len)?.get(slot as usize).copied()
    }

    /// [`Self::set_slot`], and what a mob makes of being dressed (`LivingEntity.onEquipItem`).
    pub fn dress_slot(&mut self, rt: &TenantRuntime, eid: i32, slot: i32, s: ItemStack) -> bool {
        let k = worn(slot).filter(|_| self.mobs.iter().any(|m| m.entity_id == eid));
        let old = k.and_then(|_| self.slot(eid, slot));
        if !self.set_slot(eid, slot, s) {
            return false;
        }
        if let (Some(k), Some(old)) = (k, old) {
            if !(old.is_empty() && s.is_empty() || old.can_stack_with(&s)) {
                rt.equip_sound(self, eid, k, &s);
            }
        }
        true
    }

    /// `Entity.getSlot(slot).set(item)`
    pub fn set_slot(&mut self, eid: i32, slot: i32, s: ItemStack) -> bool {
        if self.slot(eid, slot).is_none() || !fits(slot, &s) {
            return false;
        }
        self.survival_dirty = true;
        if let Some(p) = self.players.get_mut(&eid) {
            let i = &mut p.inventory;
            let to = match slot {
                0..=8 => &mut i.slots[36 + slot as usize],
                200..=226 => &mut i.ender_chest[slot as usize - 200],
                499 => &mut i.cursor,
                500..=503 => &mut i.slots[slot as usize - 499],
                98 => &mut i.slots[36 + p.held_slot as usize % 9],
                99 => &mut i.slots[45],
                100..=103 => &mut i.slots[108 - slot as usize],
                105 | 106 => return false,
                _ => &mut i.slots[slot as usize],
            };
            *to = s;
            if (500..504).contains(&slot) {
                i.recompute_player_craft_output();
            }
            return true;
        }
        if let Some(m) = self.mobs.iter_mut().find(|m| m.entity_id == eid) {
            if let Some(k) = worn(slot) {
                m.equipment.get_or_insert_with(|| Box::new([ItemStack::EMPTY; 8]))[k] = s;
            } else if let Some(v) = super::villager::villager_mut(m) {
                v.inventory.resize(v.inventory.len().max(slot as usize - 299), ItemStack::EMPTY);
                v.inventory[slot as usize - 300] = s;
            }
            return true;
        }
        if let Some(i) = self.dropped_items.iter_mut().find(|i| i.entity_id == eid) {
            i.item = s;
            return true;
        }
        if let Some((e, k)) = self.generic_entities.iter_mut().find(|i| i.entity_id == eid).and_then(|e| shown_in(e.kind()).map(|k| (e, k))) {
            if s.is_empty() {
                e.nbt_mut().remove(k);
            } else {
                // Frames show one of it.
                let one = if k == "Item" { ItemStack { count: 1, ..s } } else { s };
                e.nbt_mut().put(k, super::nbt::Tag::Compound(super::entity_nbt::item_nbt(&one)));
            }
            return true;
        }
        let to = self.vehicles.iter_mut().find(|v| v.entity_id == eid).and_then(|v| v.container.as_mut()).and_then(|c| c.get_mut(slot as usize));
        to.map(|t| *t = s).is_some()
    }
}

/// Components a loot function wrote as text go where they are kept.
fn settle(s: &mut ItemStack) {
    const TYPED: [&str; 9] = [
        "custom_name", "damage", "enchantments", "stored_enchantments", "potion_contents", "unbreakable", "repair_cost", "dyed_color", "container",
    ];
    for name in TYPED {
        let Some(v) = s.component(name) else { continue };
        s.modify_extra(|e| e.components.retain(|c| c.0 != name));
        if let Ok(v) = super::nbt::parse_snbt(&v) {
            let mut c = super::nbt::Compound::new();
            c.put(name, v);
            let _ = super::cmd_items::apply_components(s, &c);
        }
    }
}

/// What an item came from, or goes to.
enum Spot {
    Block(BlockPos),
    Entities(Vec<super::selector::EntityView>),
}

impl TenantRuntime {
    /// False when `root` is not one of these commands.
    pub(crate) fn more_command(&self, g: &mut TenantInner, eid: i32, line: &str, root: &str, a: &[&str], interner: &SectionInterner) -> bool {
        let src = self.player_source(g, eid);
        let r = match root {
            "item" => self.cmd_item(g, eid, &src, a),
            "enchant" => self.cmd_enchant(g, eid, &src, a),
            "fillbiome" => self.cmd_fillbiome(g, eid, &src, a),
            "spectate" => self.cmd_spectate(g, eid, &src, a),
            "transfer" => self.cmd_transfer(g, eid, &src, a),
            "function" | "schedule" => self.cmd_function(root, a),
            "return" => match a {
                ["run", rest @ ..] => {
                    self.vanilla_command(g, eid, &rest.join(" "), interner);
                    Ok(())
                }
                ["fail"] => {
                    g.outcome = (false, 0);
                    Ok(())
                }
                [v] => {
                    g.outcome = (true, v.parse().unwrap_or(0));
                    Ok(())
                }
                _ => Err(unknown()),
            },
            "datapack" => self.cmd_datapack(g, eid, a),
            "reload" => match a {
                [] => {
                    self.cmd_success(g, eid, tr("reload.success", vec![]), true);
                    Ok(())
                }
                _ => Err(syntax_error(Text::tr("command.unknown.argument", vec![]), line, line.len() - a.join(" ").len())),
            },
            "save-off" | "save-on" => {
                let off = root == "save-off";
                if std::mem::replace(&mut g.no_save, off) == off {
                    Err(tr(if off { "save.alreadyOff" } else { "save.alreadyOn" }, vec![]))
                } else {
                    self.cmd_success(g, eid, tr(if off { "save.disabled" } else { "save.enabled" }, vec![]), true);
                    Ok(())
                }
            }
            "waypoint" => self.cmd_waypoint(g, eid, &src, a),
            "dialog" => self.cmd_dialog(g, eid, &src, line, a),
            "stop" => {
                self.cmd_success(g, eid, tr("stop.stopping", vec![]), true);
                // Without players the world goes to sleep; joining starts it again.
                let why = Text::tr("multiplayer.disconnect.server_shutdown", vec![]);
                for p in g.players.values() {
                    let _ = p.tx.try_send(build_packet(play_cb::DISCONNECT, self.compression(), |w| why.write_nbt(w)));
                    p.tx.close();
                }
                Ok(())
            }
            "ban-ip" | "pardon-ip" => self.cmd_ban_ip(g, eid, root == "ban-ip", a),
            "help" => {
                let op = g.players.get(&eid).is_none_or(|p| g.is_op(&p.username));
                match super::brigadier::help(line.split_once(' ').map_or("", |l| l.1), op) {
                    Some(l) => {
                        g.result = Some(l.len() as i32);
                        l.into_iter().for_each(|s| self.cmd_success(g, eid, Text::lit(s), false));
                        Ok(())
                    }
                    None => Err(Text::tr("commands.help.failed", vec![])),
                }
            }
            "version" | "ver" | "about" => {
                let msg = match a {
                    [] => Text::lit(format!("This server is running AtomicMC for Minecraft {}", atomic_protocol::MC_VERSION)),
                    _ => Text::Concat(vec![
                        Text::lit("This server is not running any plugin by that name.\n"),
                        Text::lit("Use /plugins to get a list of plugins.").suggest("/plugins"),
                    ]),
                };
                self.cmd_success(g, eid, msg, false);
                Ok(())
            }
            _ => return false,
        };
        if let Err(e) = r {
            self.cmd_failure(g, eid, e);
        }
        true
    }

    /// `BlockPosArgument.getLoadedBlockPos`
    pub(crate) fn loaded_pos(&self, g: &TenantInner, dim: Dimension, p: BlockPos) -> Result<BlockPos, Text> {
        if !g.chunk_loaded(dim, ChunkPos::from_block(p.x, p.z)) {
            return Err(Text::tr("argument.pos.unloaded", vec![]));
        }
        if !(dim.min_y()..=dim.max_y()).contains(&p.y) || p.x.abs() > 30_000_000 || p.z.abs() > 30_000_000 {
            return Err(Text::tr("argument.pos.outofworld", vec![]));
        }
        Ok(p)
    }

    fn block_at(&self, g: &TenantInner, src: &Source, a: &[&str]) -> Result<BlockPos, Text> {
        let (x, y, z) = parse_block_pos(a, src).ok_or_else(unknown)?;
        self.loaded_pos(g, src.dim, BlockPos::new(x, y, z))
    }

    // ---- items ----

    /// `block <pos>` or `entity <who>`, and how many words that took.
    fn spot(&self, g: &TenantInner, src: &Source, a: &[&str], want: Want) -> Result<(Spot, usize), Text> {
        match a {
            ["block", rest @ ..] if rest.len() >= 3 => Ok((Spot::Block(self.block_at(g, src, &rest[..3])?), 4)),
            ["entity", who, ..] => Ok((Spot::Entities(self.targets(g, src, who, want)?), 2)),
            _ => Err(unknown()),
        }
    }

    /// Slots of a block that is a container by itself.
    fn slots_of(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, who: &str) -> Result<super::container::Container, Text> {
        let st = g.world_for_mut(dim).get_block(p);
        let c = Some(st).filter(|_| atomic_data::block_def_for_state(st).name != "composter").and_then(|st| self.own_container(g, dim, p, st));
        c.ok_or_else(|| tr(&format!("item.{who}.not_a_container"), at(p)))
    }

    fn cmd_item(&self, g: &mut TenantInner, eid: i32, src: &Source, a: &[&str]) -> R {
        let (op, rest) = a.split_first().ok_or_else(unknown)?;
        let (to, k) = self.spot(g, src, rest, Want::Entities)?;
        let slot = *slot_ids(rest.get(k).ok_or_else(unknown)?).first().ok_or_else(unknown)?;
        let rest = &rest[k + 1..];
        let mut modifier = None;
        let item = match (*op, rest) {
            ("modify", [m]) => {
                modifier = Some(*m);
                None
            }
            ("replace", ["with", item, count @ ..]) => {
                let mut s = parse_item_arg(item)?;
                let c: i32 = count.first().map_or(Ok(1), |c| c.parse()).map_err(|_| unknown())?;
                let max = s.max_stack_size() as i32;
                if c > max {
                    let id = Text::lit(format!("minecraft:{}", atomic_protocol::items::item_name(s.item_id)));
                    return Err(Text::tr("arguments.item.overstacked", vec![id, n(max)]));
                }
                s.count = c as u8;
                Some(s)
            }
            ("replace", ["from", from @ ..]) => {
                let (spot, k) = self.spot(g, src, from, Want::SingleEntity)?;
                let slot = *slot_ids(from.get(k).ok_or_else(unknown)?).first().ok_or_else(unknown)?;
                let none = || tr("item.source.no_such_slot", vec![n(slot)]);
                let s = match spot {
                    Spot::Block(p) => *self.slots_of(g, src.dim, p, "source")?.items.get(slot as usize).ok_or_else(none)?,
                    Spot::Entities(l) => g.slot(l[0].eid, slot).ok_or_else(none)?,
                };
                Some(match from.get(k + 1) {
                    Some(m) => self.modified(g, src, m, s)?,
                    None => s,
                })
            }
            _ => return Err(unknown()),
        };
        match to {
            Spot::Block(p) => {
                let mut c = self.slots_of(g, src.dim, p, "target")?;
                let old = c.items.clone();
                let s = *c.items.get(slot as usize).ok_or_else(|| tr("item.target.no_such_slot", vec![n(slot)]))?;
                let s = match modifier {
                    Some(m) => self.modified(g, src, m, s)?,
                    None => item.unwrap_or(s),
                };
                c.items[slot as usize] = s;
                self.store_container(g, src.dim, &c, &old);
                let mut args = at(p);
                args.push(item_display(&s));
                self.cmd_success(g, eid, tr("item.block.set.success", args), true);
            }
            Spot::Entities(l) => {
                let mut done = Vec::new();
                for e in l {
                    let Some(old) = g.slot(e.eid, slot) else { continue };
                    let s = match modifier {
                        Some(m) => self.modified(g, src, m, old)?,
                        None => item.unwrap_or(old),
                    };
                    if g.dress_slot(self, e.eid, slot, s) {
                        done.push((e, s));
                    }
                }
                g.result = Some(done.len() as i32);
                let msg = match (&done[..], item) {
                    ([], None) => return Err(tr("item.target.no_changes", vec![n(slot)])),
                    ([], Some(s)) => return Err(tr("item.target.no_changed.known_item", vec![item_display(&s), n(slot)])),
                    ([(e, s)], _) => tr("item.entity.set.success.single", vec![e.display_name(), item_display(s)]),
                    (l, None) => tr("item.entity.set.success.multiple", vec![n(l.len())]),
                    (l, Some(s)) => tr("item.entity.set.success.multiple", vec![n(l.len()), item_display(&s)]),
                };
                self.cmd_success(g, eid, msg, true);
            }
        }
        Ok(())
    }

    /// `ItemCommands.applyModifier`
    fn modified(&self, g: &mut TenantInner, src: &Source, how: &str, s: ItemStack) -> Result<ItemStack, Text> {
        let no = || Text::tr("argument.resource_or_id.no_such_element", vec![Text::lit(super::brigadier::shown_id(how)), Text::lit("minecraft:item_modifier")]);
        let v = super::nbt::parse_snbt(how).ok().filter(|_| how.starts_with(['{', '['])).ok_or_else(no)?;
        let this = src.entity.map(|e| super::drops::who(g, e)).unwrap_or_default();
        let w = g.world_for(src.dim).ok_or_else(no)?;
        let origin = BlockPos::new(src.pos.0.floor() as i32, src.pos.1.floor() as i32, src.pos.2.floor() as i32);
        let p = loot::Params { world: Some(w), origin: Some(origin), this, ..Default::default() };
        let mut r = atomic_world::worldgen::random::LegacyRandom::new(g.meta.world_age ^ 0x5DEE_CE66D);
        let mut s = loot::modify(&super::cmd_execute::json(&v), s, &p, &mut r);
        settle(&mut s);
        Ok(s)
    }

    fn cmd_enchant(&self, g: &mut TenantInner, eid: i32, src: &Source, a: &[&str]) -> R {
        let [who, what, rest @ ..] = a else { return Err(unknown()) };
        let l = self.targets(g, src, who, Want::Entities)?;
        let def = atomic_data::enchantment_by_name(what.trim_start_matches("minecraft:")).ok_or_else(unknown)?;
        let level: i32 = rest.first().map_or(Ok(1), |v| v.parse()).map_err(|_| unknown())?;
        if level > def.max_level as i32 {
            return Err(tr("enchant.failed.level", vec![n(level), n(def.max_level)]));
        }
        let one = l.len() == 1;
        let mut done = 0;
        for e in &l {
            let name = || match e.kind {
                EntityKind::Player => Text::lit(e.name.clone().unwrap_or_default()),
                _ => Text::lit(e.display_name().to_plain()),
            };
            let why = match g.slot(e.eid, 98).filter(|_| matches!(e.kind, EntityKind::Player | EntityKind::Mob)) {
                None => tr("enchant.failed.entity", vec![name()]),
                Some(s) if s.is_empty() => tr("enchant.failed.itemless", vec![name()]),
                Some(mut s) => {
                    let has: Vec<u8> = atomic_data::ENCHANTMENTS.iter().map(|d| d.id).filter(|i| s.enchant_level(*i) > 0).collect();
                    if loot::supports(def.id, s.item_id) && has.iter().all(|h| loot::compatible(*h, def.id)) {
                        s.set_enchant(def.id, level as u8);
                        g.dress_slot(self, e.eid, 98, s);
                        done += 1;
                        continue;
                    }
                    tr("enchant.failed.incompatible", vec![Text::lit(plain_name(&s))])
                }
            };
            if one {
                return Err(why);
            }
        }
        if done == 0 {
            return Err(tr("enchant.failed", vec![]));
        }
        g.result = Some(done);
        // Enchantment.getFullname
        let mut full = vec![Text::tr(format!("enchantment.minecraft.{}", def.name), vec![])];
        if level != 1 || def.max_level != 1 {
            full.extend([Text::lit(" "), Text::tr(format!("enchantment.level.{level}"), vec![])]);
        }
        let (kind, last) = if one { ("single", l[0].display_name()) } else { ("multiple", n(l.len())) };
        self.cmd_success(g, eid, tr(&format!("enchant.success.{kind}"), vec![Text::Concat(full).color(if def.name.ends_with("_curse") { "red" } else { "gray" }), last]), true);
        Ok(())
    }

    // ---- biomes ----

    fn cmd_fillbiome(&self, g: &mut TenantInner, eid: i32, src: &Source, a: &[&str]) -> R {
        if a.len() < 7 {
            return Err(unknown());
        }
        let (p, q) = (self.block_at(g, src, &a[..3])?, self.block_at(g, src, &a[3..6])?);
        let new = biome_id(a[6].trim_start_matches("minecraft:"));
        let only: Option<Vec<u8>> = a.get(8).map(|f| match f.strip_prefix('#') {
            Some(t) => atomic_world::worldgen::data::tag_entries("worldgen/biome", t.trim_start_matches("minecraft:")).into_iter().map(biome_id).collect(),
            None => vec![biome_id(f.trim_start_matches("minecraft:"))],
        });
        let span = |a: i32, b: i32| (a.min(b) >> 2 << 2, a.max(b) >> 2 << 2);
        let (x, y, z) = (span(p.x, q.x), span(p.y, q.y), span(p.z, q.z));
        let len = |s: (i32, i32)| (s.1 - s.0 + 1) as i64;
        let volume = len(x) * len(y) * len(z);
        let limit = g.gamerules.get_int(GameRules::index_of("commandModificationBlockLimit").unwrap_or(26)) as i64;
        if volume > limit {
            return Err(tr("fillbiome.toobig", vec![n(limit), n(volume)]));
        }
        let chunks: Vec<ChunkPos> =
            (z.0 >> 4..=z.1 >> 4).flat_map(|cz| (x.0 >> 4..=x.1 >> 4).map(move |cx| ChunkPos::new(cx, cz))).collect();
        if chunks.iter().any(|c| !g.chunk_loaded(src.dim, *c)) {
            return Err(Text::tr("argument.pos.unloaded", vec![]));
        }
        let min = src.dim.min_y();
        let w = g.world_for_mut(src.dim);
        let mut count = 0;
        for c in &chunks {
            for s in (y.0 - min) >> 4..=(y.1 - min) >> 4 {
                let old = w.section_biomes(*c, s as usize);
                let mut quarts = [0u8; 64];
                for (i, b) in quarts.iter_mut().enumerate() {
                    *b = old.get(i & 3, i >> 4, i >> 2 & 3);
                    let (bx, by, bz) = ((c.x << 4) + ((i as i32 & 3) << 2), min + (s << 4) + ((i as i32 >> 4) << 2), (c.z << 4) + ((i as i32 >> 2 & 3) << 2));
                    let inside = (x.0..=x.1).contains(&bx) && (y.0..=y.1).contains(&by) && (z.0..=z.1).contains(&bz);
                    if inside && only.as_ref().is_none_or(|l| l.contains(b)) {
                        *b = new;
                        count += 1;
                    }
                }
                w.painted.insert((*c, s as u8), SectionBiomes::from_quarts(&quarts));
            }
        }
        g.keep_painted();
        // ChunkMap.resendBiomesForChunks
        let packets: Vec<(i32, bytes::Bytes)> = g
            .players
            .values()
            .filter(|p| p.dimension == src.dim)
            .filter_map(|p| {
                let l: Vec<ChunkPos> = chunks.iter().copied().filter(|c| p.loaded_chunks.contains(c)).collect();
                (!l.is_empty()).then(|| (p.entity_id, g.world_for(src.dim).map(|w| w.encode_biomes(&l, self.compression())).unwrap_or_default()))
            })
            .collect();
        for (id, pkt) in packets {
            let _ = g.players[&id].tx.try_send(pkt);
        }
        g.result = Some(count);
        self.cmd_success(g, eid, tr("fillbiome.success.count", [count, x.0, y.0, z.0, x.1, y.1, z.1].map(n).to_vec()), true);
        Ok(())
    }

    // ---- cameras ----

    fn cmd_spectate(&self, g: &mut TenantInner, eid: i32, src: &Source, a: &[&str]) -> R {
        let target = a.first().map(|t| self.targets(g, src, t, Want::SingleEntity)).transpose()?.map(|l| l[0].clone());
        let who = match a.get(1) {
            Some(t) => self.targets(g, src, t, Want::SinglePlayer)?[0].eid,
            None => src.entity.filter(|e| g.players.contains_key(e)).ok_or_else(|| Text::tr("permissions.requires.player", vec![]))?,
        };
        if target.as_ref().is_some_and(|t| t.eid == who) {
            return Err(tr("spectate.self", vec![]));
        }
        if g.players[&who].gamemode != 3 {
            return Err(tr("spectate.not_spectator", vec![self.name_of(g, who)]));
        }
        self.set_camera(g, who, target.as_ref().map(|t| t.eid));
        let msg = match target {
            Some(t) => tr("spectate.success.started", vec![t.display_name()]),
            None => tr("spectate.success.stopped", vec![]),
        };
        self.cmd_success(g, eid, msg, false);
        Ok(())
    }

    /// `ServerPlayer.setCamera`
    pub(crate) fn set_camera(&self, g: &mut TenantInner, eid: i32, to: Option<i32>) {
        let to = to.filter(|t| *t != eid);
        let Some(p) = g.players.get_mut(&eid).filter(|p| p.camera != to) else { return };
        p.camera = to;
        let (x, y, z) = to.and_then(|t| g.entity_view(t)).map_or_else(|| (g.players[&eid].x, g.players[&eid].y, g.players[&eid].z), |v| v.pos);
        let Some(p) = g.players.get_mut(&eid) else { return };
        let rot = (p.yaw, p.pitch);
        super::player_move::send_teleport(p, [x, y, z], rot, 0, self.compression());
        let _ = p.tx.try_send(build_packet(play_cb::SET_CAMERA, self.compression(), |w| w.write_varint(to.unwrap_or(eid))));
    }

    /// Spectators go where the entity goes they look through (`ServerPlayer.tick`).
    pub(crate) fn tick_cameras(&self, g: &mut TenantInner) {
        let l: Vec<(i32, i32)> = g.players.values().filter_map(|p| Some((p.entity_id, p.camera?))).collect();
        for (eid, to) in l {
            let view = g.entity_view(to).filter(|_| g.mobs.iter().find(|m| m.entity_id == to).is_none_or(|m| m.health > 0.0));
            let p = &g.players[&eid];
            match view.filter(|v| v.dim == p.dimension && p.gamemode == 3 && !p.vitals.is_sneaking) {
                Some(v) => {
                    let (yaw, pitch) = g.rotation(to);
                    if let Some(p) = g.players.get_mut(&eid) {
                        (p.x, p.y, p.z, p.yaw, p.pitch) = (v.pos.0, v.pos.1, v.pos.2, yaw, pitch);
                    }
                }
                None => self.set_camera(g, eid, None),
            }
        }
    }

    fn cmd_transfer(&self, g: &mut TenantInner, eid: i32, src: &Source, a: &[&str]) -> R {
        let host = a.first().ok_or_else(unknown)?.trim_matches('"').to_string();
        let port: i32 = a.get(1).map_or(Ok(25565), |p| p.parse()).map_err(|_| unknown())?;
        let l = match a.get(2) {
            Some(t) => self.targets(g, src, t, Want::Players)?,
            None => src.entity.and_then(|e| g.entity_view(e)).into_iter().collect(),
        };
        let pkt = build_packet(play_cb::TRANSFER, self.compression(), |w| {
            w.write_str(&host);
            w.write_varint(port);
        });
        for t in &l {
            if let Some(p) = g.players.get(&t.eid) {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
        g.result = Some(l.len() as i32);
        let (kind, first) = match &l[..] {
            [] => return Err(tr("transfer.error.no_players", vec![])),
            [one] => ("single", one.display_name()),
            _ => ("multiple", n(l.len())),
        };
        self.cmd_success(g, eid, tr(&format!("transfer.success.{kind}"), vec![first, Text::lit(host), n(port)]), true);
        Ok(())
    }

    fn cmd_waypoint(&self, g: &mut TenantInner, eid: i32, src: &Source, a: &[&str]) -> R {
        match a {
            ["list"] => {
                let dim = Text::lit(src.dim.registry_name());
                let mut l: Vec<_> = g
                    .players
                    .values()
                    .filter(|p| p.dimension == src.dim && super::living::player_attribute(p, "waypoint_transmit_range") > 0.0)
                    .map(|p| p.entity_id)
                    .collect();
                l.sort_unstable();
                g.result = Some(l.len() as i32);
                let msg = if l.is_empty() {
                    tr("waypoint.list.empty", vec![dim])
                } else {
                    tr("waypoint.list.success", vec![n(l.len()), dim, format_list(l.iter().filter_map(|e| transmitter(g, *e)).collect())])
                };
                self.cmd_success(g, eid, msg, false);
                Ok(())
            }
            ["modify", who, rest @ ..] => {
                let t = self.targets(g, src, who, Want::SingleEntity)?.swap_remove(0);
                if !matches!(t.kind, EntityKind::Player | EntityKind::Mob) {
                    return Err(Text::tr("argument.waypoint.invalid", vec![]));
                }
                let colors = super::server_state::FORMATS.iter().zip(super::server_state::FORMAT_COLORS);
                let msg = match rest {
                    ["color", "reset"] => {
                        self.change_waypoint(g, t.eid, |i| i.0 = None);
                        tr("waypoint.modify.color.reset", vec![])
                    }
                    ["color", "hex", c] => {
                        let c = u32::from_str_radix(c.trim_start_matches('#'), 16).map_err(|_| unknown())?;
                        self.change_waypoint(g, t.eid, |i| i.0 = Some(c));
                        tr("waypoint.modify.color", vec![Text::lit(format!("{c:06X}")).color(&format!("#{c:06X}"))])
                    }
                    ["color", name] => {
                        let (_, c) = colors.into_iter().find(|c| c.0 == name).ok_or_else(unknown)?;
                        self.change_waypoint(g, t.eid, |i| i.0 = Some(c as u32));
                        tr("waypoint.modify.color", vec![Text::lit(*name).color(name)])
                    }
                    ["style", rest @ ..] => {
                        let style = rest.get(1).map(|s| super::brigadier::shown_id(s));
                        self.change_waypoint(g, t.eid, |i| i.1 = style);
                        tr("waypoint.modify.style", vec![])
                    }
                    _ => return Err(unknown()),
                };
                g.result = Some(0);
                self.cmd_success(g, eid, msg, false);
                Ok(())
            }
            _ => Err(unknown()),
        }
    }

    fn cmd_dialog(&self, g: &mut TenantInner, eid: i32, src: &Source, line: &str, a: &[&str]) -> R {
        let (key, who, pkt) = match a {
            ["show", who, what] => {
                let id = super::brigadier::shown_id(what);
                let pkt = if what.starts_with('{') {
                    let c = super::nbt::parse_snbt_compound(what).map_err(|_| unknown())?;
                    // Clients hang up on what they cannot read.
                    const KINDS: [&str; 5] = ["notice", "server_links", "dialog_list", "multi_action", "confirmation"];
                    let kind = c.get("type").and_then(super::nbt::Tag::as_str).unwrap_or("").trim_start_matches("minecraft:").to_string();
                    if !KINDS.contains(&kind.as_str()) || c.get("title").is_none() {
                        let why = format!("Unknown registry key in ResourceKey[minecraft:root / minecraft:dialog_type]: minecraft:{kind}");
                        return Err(syntax_error(Text::tr("argument.resource_or_id.failed_to_parse", vec![Text::lit(why)]), line, line.len()));
                    }
                    build_packet(play_cb::SHOW_DIALOG, self.compression(), |w| {
                        w.write_varint(0);
                        let mut b = vec![10];
                        super::nbt::Tag::Compound(c.clone()).write_payload(&mut b);
                        w.write_bytes(&b);
                    })
                } else {
                    let i = atomic_protocol::shared::registry_index("dialog", id.trim_start_matches("minecraft:"));
                    let i = i.ok_or_else(|| Text::tr("argument.resource_or_id.no_such_element", vec![Text::lit(id), Text::lit("minecraft:dialog")]))?;
                    build_packet(play_cb::SHOW_DIALOG, self.compression(), |w| w.write_varint(i + 1))
                };
                ("show", who, pkt)
            }
            ["clear", who] => ("clear", who, build_packet(play_cb::CLEAR_DIALOG, self.compression(), |_| {})),
            _ => return Err(unknown()),
        };
        let l = self.targets(g, src, who, Want::Players)?;
        for t in &l {
            if let Some(p) = g.players.get(&t.eid) {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
        g.result = Some(l.len() as i32);
        let (kind, last) = if l.len() == 1 { ("single", l[0].display_name()) } else { ("multiple", n(l.len())) };
        self.cmd_success(g, eid, tr(&format!("dialog.{key}.{kind}"), vec![last]), true);
        Ok(())
    }

    // ---- data packs ----

    /// Worlds have the functions of the vanilla data pack: none.
    fn cmd_function(&self, root: &str, a: &[&str]) -> R {
        let (name, scheduled) = match (root, a) {
            ("schedule", ["function", f, _, ..]) => (f, true),
            ("schedule", ["clear", f]) => return Err(tr("schedule.cleared.failure", vec![Text::lit(super::brigadier::shown_id(f))])),
            ("function", [f, ..]) => (f, false),
            _ => return Err(unknown()),
        };
        let id = Text::lit(super::brigadier::shown_id(name.trim_start_matches('#')));
        if name.starts_with('#') && !scheduled {
            return Err(tr("function.scheduled.no_functions", vec![id]));
        }
        let kind = if name.starts_with('#') { "tag" } else { "unknown" };
        Err(Text::tr(format!("arguments.function.{}", if kind == "tag" { "tag.unknown" } else { kind }), vec![id]))
    }

    fn cmd_datapack(&self, g: &mut TenantInner, eid: i32, a: &[&str]) -> R {
        const PACKS: [(&str, &str); 3] = [("vanilla", "builtin"), ("file/bukkit", "world"), ("paper", "builtin")];
        // `PackLocationInfo.createChatLink`
        let link = |p: &(&str, &str)| {
            let source = Text::tr(format!("pack.source.{}", p.1), vec![]);
            let (title, about) = match p.0 {
                "vanilla" => (Text::tr("dataPack.vanilla.name", vec![]), Text::tr("dataPack.vanilla.description", vec![])),
                "paper" => (Text::lit("paper"), Text::lit("Built-in Paper Datapack")),
                _ => (Text::lit("bukkit"), Text::lit("Data pack for resources provided by Bukkit plugins")),
            };
            let id = if p.0.contains('/') { format!("\"{}\"", p.0) } else { p.0.to_string() };
            Text::tr("chat.square_brackets", vec![Text::tr("pack.nameAndSource", vec![Text::lit(p.0), source]).color("gray")])
                .color("green")
                .insertion(&id)
                .hover_text(&Text::Concat(vec![title, Text::lit("\n"), about]))
        };
        match a {
            ["list", rest @ ..] => {
                if rest.first() != Some(&"available") {
                    g.result = Some(3);
                    let l = format_list(PACKS.iter().map(link).collect());
                    self.cmd_success(g, eid, tr("datapack.list.enabled.success", vec![n(3), l]), false);
                }
                if rest.first() != Some(&"enabled") {
                    g.result = Some(3 * rest.is_empty() as i32);
                    self.cmd_success(g, eid, tr("datapack.list.available.none", vec![]), false);
                }
                Ok(())
            }
            [op @ ("enable" | "disable"), name, ..] => {
                let name = name.trim_matches('"');
                let known = PACKS.iter().any(|p| p.0 == name);
                let why = match (known, *op) {
                    (false, _) => "datapack.unknown",
                    (_, "enable") => "datapack.enable.failed",
                    // A server cannot go without what it is made of.
                    _ => "datapack.disable.failed.feature",
                };
                Err(tr(why, vec![Text::lit(name)]))
            }
            _ => Err(unknown()),
        }
    }

    // ---- addresses ----

    fn cmd_ban_ip(&self, g: &mut TenantInner, eid: i32, ban: bool, a: &[&str]) -> R {
        let who = a.first().ok_or_else(unknown)?;
        let ip = who.parse::<std::net::IpAddr>().ok();
        let ip = match ip {
            None if ban => g.players.values().find(|p| p.username.eq_ignore_ascii_case(who)).and_then(|p| p.client.address),
            ip => ip,
        };
        let ip = ip.ok_or_else(|| tr(if ban { "banip.invalid" } else { "pardonip.invalid" }, vec![]))?.to_string();
        let known = g.access.banned_ips.iter().any(|b| b.name == ip);
        if known == ban {
            return Err(tr(if ban { "banip.failed" } else { "pardonip.failed" }, vec![]));
        }
        g.access_dirty = true;
        if !ban {
            g.access.banned_ips.retain(|b| b.name != ip);
            self.cmd_success(g, eid, tr("pardonip.success", vec![Text::lit(ip)]), true);
            return Ok(());
        }
        let reason = if a.len() > 1 { a[1..].join(" ") } else { "Banned by an operator.".into() };
        let created_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        g.access.banned_ips.push(crate::panel::BanEntry { name: ip.clone(), reason: reason.clone(), created_at });
        self.cmd_success(g, eid, tr("banip.success", vec![Text::lit(ip.clone()), Text::lit(reason)]), true);
        let l: Vec<String> = g.players.values().filter(|p| p.client.address.is_some_and(|x| x.to_string() == ip)).map(|p| p.username.clone()).collect();
        g.result = Some(l.len() as i32);
        if !l.is_empty() {
            self.cmd_success(g, eid, tr("banip.info", vec![n(l.len()), format_list(l.iter().map(Text::lit).collect())]), true);
        }
        let why = Text::tr("multiplayer.disconnect.ip_banned", vec![]);
        for p in g.players.values().filter(|p| l.contains(&p.username)) {
            let _ = p.tx.try_send(build_packet(play_cb::DISCONNECT, self.compression(), |w| why.write_nbt(w)));
            p.tx.close();
        }
        Ok(())
    }
}

impl TenantInner {
    /// Chunks that take part in the world: around players, and those kept by a command.
    pub fn chunk_loaded(&self, dim: Dimension, c: ChunkPos) -> bool {
        let near = |x: i32, z: i32, r: i32| (c.x - x).abs() <= r && (c.z - z).abs() <= r;
        // Chunks that tick have loaded ones around them.
        if self.players.values().any(|p| p.dimension == dim && near(p.center_chunk.x, p.center_chunk.z, p.view_distance + 2)) {
            return true;
        }
        let radius = self.gamerules.get_int(GameRules::index_of("spawnChunkRadius").unwrap_or(0));
        if dim == Dimension::Overworld && radius > 0 {
            let s = self.spawn_point();
            if near(s.x >> 4, s.z >> 4, radius + 1) {
                return true;
            }
        }
        self.state.forced.contains(&(dim as u8, c.x, c.z))
    }

    /// Painted biomes are kept with what commands set up.
    fn keep_painted(&mut self) {
        let mut l = Vec::new();
        for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
            for ((c, s), b) in self.world_for(dim).into_iter().flat_map(|w| &w.painted) {
                let quarts = match b {
                    SectionBiomes::Uniform(b) => vec![*b],
                    SectionBiomes::Mixed(q) => q.to_vec(),
                };
                // By name: numbers change between versions.
                let names = quarts.into_iter().map(|b| biome_name(b).to_string()).collect();
                l.push((dim as u8, c.x, c.z, *s, names));
            }
        }
        self.state.painted = l;
        self.survival_dirty = true;
    }
}

/// Painted biomes of a dimension.
pub fn painted(l: &[(u8, i32, i32, u8, Vec<String>)], dim: Dimension) -> rustc_hash::FxHashMap<(ChunkPos, u8), SectionBiomes> {
    let one = |names: &[String]| match names {
        [b] => SectionBiomes::Uniform(biome_id(b)),
        l => {
            let mut q = [0u8; 64];
            q.iter_mut().zip(l).for_each(|(q, b)| *q = biome_id(b));
            SectionBiomes::from_quarts(&q)
        }
    };
    l.iter().filter(|p| p.0 == dim as u8).map(|p| ((ChunkPos::new(p.1, p.2), p.3), one(&p.4))).collect()
}
