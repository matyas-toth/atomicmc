//! `/loot` (vanilla `LootCommand`).

use super::args::{parse_block_pos, parse_vec3, Source};
use super::cmd_entity::Want;
use super::cmd_items::{item_display, parse_item_arg, player_slot, PlayerSlot};
use super::commands::syntax_error;
use super::drops::{who, Drop};
use super::living::damage_id;
use crate::inventory::BlockEntityState;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::loot::{self, Params};
use atomic_world::section::SectionInterner;

/// Slots of a container block entity.
pub fn slots_mut(be: &mut BlockEntityState) -> Vec<&mut ItemStack> {
    match be {
        BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c) => c.slots.iter_mut().collect(),
        BlockEntityState::Hopper(h) => h.slots.iter_mut().collect(),
        BlockEntityState::Dispenser(d) => d.slots.iter_mut().collect(),
        BlockEntityState::BrewingStand(b) => b.slots.iter_mut().collect(),
        BlockEntityState::Furnace(f) => vec![&mut f.input, &mut f.fuel, &mut f.output],
        _ => Vec::new(),
    }
}

/// Rolled items and the table to name; the inner `None` when a failure was reported.
type Rolled = Option<Option<(Vec<ItemStack>, Option<String>)>>;

impl TenantRuntime {
    pub(crate) fn cmd_loot(&self, g: &mut TenantInner, eid: i32, line: &str, a: &[&str], interner: &SectionInterner) {
        let src = self.player_source(g, eid);
        if self.loot_command(g, eid, &src, line, a, interner).is_none() {
            self.cmd_failure(g, eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
        }
    }

    /// `None` for a syntax error; other failures have been reported.
    fn loot_command(&self, g: &mut TenantInner, eid: i32, src: &Source, line: &str, a: &[&str], interner: &SectionInterner) -> Option<()> {
        let n = match a {
            ["spawn" | "insert", ..] => 4,
            ["give", ..] => 2,
            ["replace", "entity", _, _, c, ..] => 4 + c.parse::<i32>().is_ok() as usize,
            ["replace", "block", _, _, _, _, c, ..] => 6 + c.parse::<i32>().is_ok() as usize,
            _ => return None,
        };
        let (target, from) = a.split_at_checked(n)?;
        let Some((items, table)) = self.loot_source(g, eid, src, line, from)? else { return Some(()) };
        let given: Vec<ItemStack> = match target {
            ["spawn", at @ ..] => {
                let p = parse_vec3(at, src, true)?;
                for i in &items {
                    self.spawn_dropped_item_locked(g, src.dim, *i, p.0, p.1, p.2);
                }
                items
            }
            ["give", who] => {
                let Some(l) = self.resolve_targets(g, eid, src, who, Want::Players, line) else { return Some(()) };
                let mut given = Vec::new();
                for i in &items {
                    for t in &l {
                        let Some(p) = g.players.get_mut(&t.eid) else { continue };
                        if p.inventory.add_stack(*i) == 0 {
                            given.push(*i);
                        }
                    }
                }
                l.iter().for_each(|t| self.sync_player_inventory(g, t.eid));
                given
            }
            ["insert", at @ ..] | ["replace", "block", at @ ..] => {
                let (x, y, z) = parse_block_pos(&at[..3], src)?;
                let pos = BlockPos::new(x, y, z);
                let st = g.world_for_mut(src.dim).get_block(pos);
                self.unpack_loot(g, src.dim, pos, None);
                let mut be = g.block_entities.remove(&(src.dim, pos)).or_else(|| super::cmd_world::default_block_entity(st));
                let result = be.as_mut().map(|b| place(b, target[0] == "insert", &at[3..], &items));
                if let Some(b) = be {
                    g.block_entities.insert((src.dim, pos), b);
                }
                match result {
                    Some(Ok(given)) => {
                        g.survival_dirty = true;
                        self.block_entity_changed_locked(g, src.dim, pos, interner);
                        given
                    }
                    Some(Err(Some(slot))) => {
                        self.cmd_failure(g, eid, Text::tr("commands.item.target.no_such_slot", vec![Text::lit(slot.to_string())]));
                        return Some(());
                    }
                    _ => {
                        let at = [x, y, z].map(|v| Text::lit(v.to_string())).to_vec();
                        self.cmd_failure(g, eid, Text::tr("commands.item.target.not_a_container", at));
                        return Some(());
                    }
                }
            }
            ["replace", "entity", who, slot, rest @ ..] => {
                let Some(l) = self.resolve_targets(g, eid, src, who, Want::Entities, line) else { return Some(()) };
                let n = rest.first().and_then(|c| c.parse().ok()).unwrap_or(items.len());
                let mut given = Vec::new();
                for t in &l {
                    let Some(p) = g.players.get_mut(&t.eid) else { continue };
                    let numbered = slot.split_once('.').and_then(|(a, b)| Some((a, b.parse::<usize>().ok()?)));
                    for i in 0..n {
                        let s = items.get(i).copied().unwrap_or(ItemStack::EMPTY);
                        let name = match numbered {
                            Some((group, first)) => format!("{group}.{}", first + i),
                            None => slot.to_string(),
                        };
                        match player_slot(&name, p.held_slot) {
                            Some(PlayerSlot::Container(k)) => p.inventory.slots[k] = s,
                            Some(PlayerSlot::Ender(k)) => p.inventory.ender_chest[k] = s,
                            Some(PlayerSlot::Cursor) => p.inventory.cursor = s,
                            None => continue,
                        }
                        given.push(s);
                    }
                }
                l.iter().for_each(|t| self.sync_player_inventory(g, t.eid));
                given
            }
            _ => return None,
        };
        let table = table.map(|t| Text::lit(format!("minecraft:{t}")));
        let with = if table.is_some() { "_with_table" } else { "" };
        let (kind, mut args) = match given[..] {
            [one] => ("single", vec![Text::lit(one.count.to_string()), item_display(&one)]),
            _ => ("multiple", vec![Text::lit(given.len().to_string())]),
        };
        args.extend(table);
        self.cmd_success(g, eid, Text::tr(format!("commands.drop.success.{kind}{with}"), args), false);
        Some(())
    }

    fn loot_source(&self, g: &mut TenantInner, eid: i32, src: &Source, line: &str, a: &[&str]) -> Rolled {
        let hand = |g: &TenantInner, t: Option<&&str>| -> Option<ItemStack> {
            Some(match t.copied() {
                None => ItemStack::EMPTY,
                Some("mainhand") => self.hand_item(g, eid, 0),
                Some("offhand") => self.hand_item(g, eid, 1),
                Some(i) => parse_item_arg(i).ok()?,
            })
        };
        let block = |p: (f64, f64, f64)| BlockPos::new(p.0.floor() as i32, p.1.floor() as i32, p.2.floor() as i32);
        if let ["loot" | "fish", t, ..] = a {
            if loot::table(t).is_none() {
                let t = Text::lit(format!("minecraft:{}", t.trim_start_matches("minecraft:")));
                let msg = Text::tr("argument.resource_or_id.no_such_element", vec![t, Text::lit("minecraft:loot_table")]);
                self.cmd_failure(g, eid, syntax_error(msg, line, line.len()));
                return Some(None);
            }
        }
        g.world_for_mut(src.dim);
        let this = src.entity.map(|e| who(g, e)).unwrap_or_default();
        match a {
            ["loot", t] => {
                let w = g.world_for(src.dim)?;
                let p = Params { world: Some(w), origin: Some(block(src.pos)), this, ..Params::default() };
                Some(Some((loot::table(t)?.items(&p, &w.loot, 0), None)))
            }
            ["fish", t, x, y, z, tool @ ..] if tool.len() < 2 => {
                let (x, y, z) = parse_block_pos(&[x, y, z], src)?;
                let tool = hand(g, tool.first())?;
                let w = g.world_for(src.dim)?;
                let p = Params { world: Some(w), origin: Some(BlockPos::new(x, y, z)), this, tool: Some(tool), ..Params::default() };
                Some(Some((loot::table(t)?.items(&p, &w.loot, 0), None)))
            }
            ["mine", x, y, z, tool @ ..] if tool.len() < 2 => {
                let (x, y, z) = parse_block_pos(&[x, y, z], src)?;
                let pos = BlockPos::new(x, y, z);
                let tool = hand(g, tool.first())?;
                let st = g.world_for_mut(src.dim).get_block(pos);
                let name = atomic_data::block_def_for_state(st).name;
                if loot::block_table(st).is_none() {
                    let block = Text::tr(format!("block.minecraft.{name}"), vec![]);
                    self.cmd_failure(g, eid, Text::tr("commands.drop.no_loot_table.block", vec![block]));
                    return Some(None);
                }
                let be = g.block_entities.get(&(src.dim, pos)).cloned();
                let extra = g.block_entity_extra.get(&(src.dim, pos)).cloned();
                let d = Drop { st, tool, by: src.entity, explosion: None, be: be.as_ref(), extra: extra.as_ref() };
                let items = self.block_drops(g, src.dim, pos, &d);
                Some(Some((items, Some(format!("blocks/{name}")))))
            }
            ["kill", t] => {
                let Some(l) = self.resolve_targets(g, eid, src, t, Want::SingleEntity, line) else { return Some(None) };
                let e = &l[0];
                let Some(m) = g.mobs.iter().find(|m| m.entity_id == e.eid) else {
                    if e.type_name == "player" {
                        return Some(Some((Vec::new(), Some("entities/player".into()))));
                    }
                    let msg = Text::tr("commands.drop.no_loot_table.entity", vec![e.display_name()]);
                    self.cmd_failure(g, eid, msg);
                    return Some(None);
                };
                let by_player = src.entity.is_some_and(|e| g.players.contains_key(&e));
                let items = self.mob_loot(g, m, src.entity, by_player, damage_id("magic"));
                Some(Some((items, Some(format!("entities/{}", e.type_name)))))
            }
            _ => None,
        }
    }
}

/// Put items into a container; the error is the slot that does not exist, if the block has slots.
fn place(be: &mut BlockEntityState, insert: bool, rest: &[&str], items: &[ItemStack]) -> Result<Vec<ItemStack>, Option<usize>> {
    let mut slots = slots_mut(be);
    if slots.is_empty() {
        return Err(None);
    }
    let mut given = Vec::new();
    if !insert {
        let k: usize = rest.first().and_then(|s| s.strip_prefix("container.").unwrap_or(s).parse().ok()).unwrap_or(0);
        let n = rest.get(1).and_then(|c| c.parse().ok()).unwrap_or(items.len());
        if k >= slots.len() {
            return Err(Some(k));
        }
        for i in 0..n {
            if let Some(d) = slots.get_mut(k + i) {
                **d = items.get(i).copied().unwrap_or(ItemStack::EMPTY);
                given.push(**d);
            }
        }
        return Ok(given);
    }
    for i in items {
        let mut left = *i;
        let mut done = false;
        for s in slots.iter_mut() {
            if left.count == 0 {
                break;
            }
            if s.is_empty() {
                **s = left;
                done = true;
                break;
            }
            if s.can_stack_with(&left) {
                let n = left.count.min(left.max_stack_size().saturating_sub(s.count));
                s.count += n;
                left.count -= n;
                done = true;
            }
        }
        if done {
            given.push(*i);
        }
    }
    Ok(given)
}
