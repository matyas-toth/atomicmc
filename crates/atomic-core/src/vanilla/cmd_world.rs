//! World-editing vanilla commands: `/setblock`, `/fill`, `/clone` (`SetBlockCommand`,
//! `FillCommand`, `CloneCommands`), with block-entity lifecycle and deferred neighbour updates.

use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::section::SectionInterner;
use atomic_world::Dimension;

use super::args::{parse_block_pos, Source};
use super::commands::syntax_error;
use super::gamerules::GameRules;
use crate::inventory::{
    BeaconState, BlockEntityState, BrewingStandState, ChestState, DispenserState, FurnaceState, HopperState,
};
use crate::tenant::{TenantInner, TenantRuntime};

/// Fresh block entity for a block state, if the block has one AtomicMC simulates.
pub fn default_block_entity(state: u16) -> Option<BlockEntityState> {
    let name = atomic_data::block_def_for_state(state).name;
    Some(match name {
        "chest" | "trapped_chest" | "barrel" => BlockEntityState::Chest(ChestState::default()),
        n if n.ends_with("shulker_box") => BlockEntityState::ShulkerBox(ChestState::default()),
        "furnace" => BlockEntityState::Furnace(FurnaceState::new_station(0)),
        "blast_furnace" => BlockEntityState::Furnace(FurnaceState::new_station(1)),
        "smoker" => BlockEntityState::Furnace(FurnaceState::new_station(2)),
        "brewing_stand" => BlockEntityState::BrewingStand(BrewingStandState::default()),
        "hopper" => BlockEntityState::Hopper(HopperState::default()),
        "dispenser" | "dropper" => BlockEntityState::Dispenser(DispenserState::default()),
        "beacon" => BlockEntityState::Beacon(BeaconState::new(-1, -1)),
        _ if atomic_data::state_props::has_block_entity(state) => BlockEntityState::Generic,
        _ => return None,
    })
}

/// Vanilla default NBT of data-only block entities (`SignBlockEntity` text sides etc.).
pub fn default_block_entity_extra(state: u16) -> Option<super::nbt::Compound> {
    use super::nbt::{Compound, Tag};
    let name = atomic_data::block_def_for_state(state).name;
    if name.ends_with("command_block") {
        let mut c = Compound::new();
        c.put("Command", Tag::String(String::new()));
        c.put("SuccessCount", Tag::Int(0));
        c.put("TrackOutput", Tag::Byte(1));
        c.put("UpdateLastExecution", Tag::Byte(1));
        c.put("powered", Tag::Byte(0));
        c.put("conditionMet", Tag::Byte(0));
        c.put("auto", Tag::Byte((name == "chain_command_block") as i8));
        return Some(c);
    }
    if name.ends_with("_sign") {
        let side = || {
            let mut c = Compound::new();
            c.put("has_glowing_text", Tag::Byte(0));
            c.put("color", Tag::String("black".into()));
            c.put("messages", Tag::List((0..4).map(|_| Tag::String(String::new())).collect()));
            Tag::Compound(c)
        };
        let mut c = Compound::new();
        c.put("front_text", side());
        c.put("back_text", side());
        c.put("is_waxed", Tag::Byte(0));
        return Some(c);
    }
    None
}

/// Vanilla `BlockPredicateArgument`: block (+ only the listed properties) or `#tag`.
#[derive(Debug, Clone)]
pub enum BlockPredicate {
    Block { block_id: u16, props: Vec<(String, String)> },
    /// Properties a block does not have, or not with that value, do not match.
    Tag(u16, Vec<(String, String)>),
}

/// `a=b,c=d` between the brackets of a block argument.
fn listed_properties(s: &str) -> Vec<(String, String)> {
    let Some(i) = s.find('[').filter(|i| s.find('{').is_none_or(|b| *i < b)) else { return Vec::new() };
    let inner = s[i + 1..].split(']').next().unwrap_or("");
    let pairs = inner.split(',').filter_map(|kv| kv.split_once('='));
    pairs.map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

impl BlockPredicate {
    pub fn parse(s: &str) -> Result<Self, Text> {
        if let Some(t) = s.strip_prefix('#') {
            let base = t.split(['[', '{']).next().unwrap_or(t);
            let base = base.strip_prefix("minecraft:").unwrap_or(base);
            return atomic_data::generated::tags::BLOCK_TAG_NAMES
                .iter()
                .find(|(n, _)| *n == base)
                .map(|&(_, id)| BlockPredicate::Tag(id, listed_properties(t)))
                .ok_or_else(|| Text::tr("arguments.block.tag.unknown", vec![Text::lit(base)]));
        }
        let (base, props) = (s.split(['[', '{']).next().unwrap_or(s), listed_properties(s));
        let base = base.strip_prefix("minecraft:").unwrap_or(base);
        let block_id = atomic_data::block_id_by_name(base)
            .ok_or_else(|| Text::tr("argument.block.id.invalid", vec![Text::lit(base)]))?;
        Ok(BlockPredicate::Block { block_id, props })
    }

    pub fn test(&self, state: u16) -> bool {
        let bid = atomic_data::state_to_block_id(state);
        let (is, props) = match self {
            BlockPredicate::Tag(t, props) => (atomic_data::block_has_tag(*t, bid), props),
            BlockPredicate::Block { block_id, props } => (*block_id == bid, props),
        };
        is && props.iter().all(|(k, v)| atomic_data::block_state::get_property(state, k) == Some(v.as_str()))
    }
}

/// Property names written explicitly in a block-state argument (`BlockInput.properties`).
fn explicit_properties(arg: &str) -> Vec<String> {
    let Some(open) = arg.find('[') else { return Vec::new() };
    let body = arg[open + 1..].trim_end_matches(|c| c != ']').trim_end_matches(']');
    body.split(',').filter_map(|kv| kv.split('=').next()).map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect()
}

/// Split the data tag off a block argument (`chest[facing=west]{Items:[]}`).
fn split_data(s: &str) -> Result<(&str, Option<super::nbt::Compound>), Text> {
    let Some(i) = s.find('{') else { return Ok((s, None)) };
    super::nbt::parse_snbt_compound(&s[i..]).map(|c| (&s[..i], Some(c))).map_err(|e| Text::lit(e))
}

fn parse_state(s: &str) -> Result<u16, Text> {
    use atomic_data::block_state::{parse_block_state, BlockStateParseError as E};
    parse_block_state(s).map_err(|e| match e {
        E::UnknownBlock(b) => Text::tr("argument.block.id.invalid", vec![Text::lit(b)]),
        E::UnknownProperty { block, property } => {
            Text::tr("argument.block.property.unknown", vec![Text::lit(block), Text::lit(property)])
        }
        E::InvalidValue { block, property, value } => Text::tr(
            "argument.block.property.invalid",
            vec![Text::lit(block), Text::lit(value), Text::lit(property)],
        ),
        E::DuplicateProperty { block, property } => {
            Text::tr("argument.block.property.duplicate", vec![Text::lit(property), Text::lit(block)])
        }
        E::Malformed => Text::tr("argument.block.property.unclosed", vec![]),
    })
}

impl TenantRuntime {
    /// Write a block with vanilla command flags (`2 | 256`): no drops from replaced containers,
    /// block entity replaced/created. Returns the old state if the block changed.
    pub fn place_block_raw_locked(
        &self,
        g: &mut TenantInner,
        dim: Dimension,
        pos: BlockPos,
        state: u16,
        be: Option<BlockEntityState>,
        interner: &SectionInterner,
    ) -> Option<u16> {
        let old = g.world_for_mut(dim).set_block_raw(pos, state, interner);
        // `LevelChunk.setBlockState` only drops the block entity when the block *type* changes;
        // a state change of the same block (e.g. furnace lit -> unlit) keeps it.
        let same_block = old.is_some_and(|o| atomic_data::state_to_block_id(o) == atomic_data::state_to_block_id(state));
        if same_block && be.is_none() && g.block_entities.contains_key(&(dim, pos)) {
            return old;
        }
        if old.is_some() && !same_block {
            // What comparators read belonged to the old block.
            g.world_for_mut(dim).container_signals.remove(&pos);
        }
        if old.is_some() || be.is_some() {
            g.block_entities.remove(&(dim, pos));
            g.block_entity_extra.remove(&(dim, pos));
            if let Some(b) = be.or_else(|| default_block_entity(state)) {
                g.block_entities.insert((dim, pos), b);
                if let Some(extra) = default_block_entity_extra(state) {
                    g.block_entity_extra.insert((dim, pos), extra);
                }
            }
            g.survival_dirty = true;
        }
        old
    }

    /// `updateNeighboursOnBlockSet` for a change already written raw; broadcasts the result.
    pub fn finish_block_change_locked(
        &self,
        g: &mut TenantInner,
        dim: Dimension,
        pos: BlockPos,
        old: u16,
        new_state: u16,
        tick: u64,
        interner: &SectionInterner,
    ) {
        let ev = g.world_for_mut(dim).after_block_change(pos, old, new_state, tick, interner);
        self.broadcast_world_events_locked(g, dim, ev);
    }

    pub fn vanilla_world_command(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        line: &str,
        root: &str,
        a: &[&str],
        interner: &SectionInterner,
    ) -> bool {
        let src = self.player_source(g, src_eid);
        let tick = g.meta.world_age.max(0) as u64;
        match root {
            "setblock" => self.cmd_setblock(g, src_eid, &src, line, a, tick, interner),
            "fill" => self.cmd_fill(g, src_eid, &src, line, a, tick, interner),
            "clone" => {
                if let Err(e) = self.cmd_clone(g, src_eid, &src, a, tick, interner) {
                    self.cmd_failure(g, src_eid, e);
                }
            }
            _ => return false,
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn cmd_setblock(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str], tick: u64, interner: &SectionInterner) {
        if a.len() < 4 {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        }
        let Some((x, y, z)) = parse_block_pos(&a[..3], src) else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.pos3d.incomplete", vec![]), line, line.len()));
            return;
        };
        let (state, data) = match split_data(a[3]).and_then(|(s, d)| Ok((parse_state(s)?, d))) {
            Ok(s) => s,
            Err(e) => {
                self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                return;
            }
        };
        let mode = a.get(4).copied().unwrap_or("replace");
        let strict = a.get(5).copied() == Some("strict") || a.get(4).copied() == Some("strict");
        let dim = src.dim;
        let pos = BlockPos::new(x, y, z);
        if let Err(e) = self.loaded_pos(g, dim, pos) {
            self.cmd_failure(g, src_eid, e);
            return;
        }
        let current = g.world_for_mut(dim).get_block(pos);
        let mut cleared = false;
        match mode {
            "keep" if !atomic_world::blocks::is_air(current) => {
                self.cmd_failure(g, src_eid, Text::tr("commands.setblock.failed", vec![]));
                return;
            }
            "destroy" => {
                // destroyBlock(pos, true): break with drops (+ particles), then place.
                self.destroy_block(g, dim, pos, true, interner);
                cleared = atomic_world::blocks::is_air(state) && atomic_world::blocks::is_air(g.world_for_mut(dim).get_block(pos));
            }
            "replace" | "keep" | "strict" => {}
            _ => {
                self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.argument", vec![]), line, line.len()));
                return;
            }
        }
        let explicit = explicit_properties(a[3]);
        let placed = if strict { state } else { g.world_for_mut(dim).command_shape(pos, state, &explicit, tick, interner) };
        match self.place_block_raw_locked(g, dim, pos, placed, None, interner) {
            Some(old) => {
                if !strict {
                    let ev = g.world_for_mut(dim).after_command_place(pos, old, placed, tick, interner);
                    self.broadcast_world_events_locked(g, dim, ev);
                    let ev = g.world_for_mut(dim).command_update_neighbours(pos, old, tick, interner);
                    self.broadcast_world_events_locked(g, dim, ev);
                } else {
                    g.block_changed(dim, pos);
                }
                if let Some(d) = &data {
                    self.set_block_entity(g, dim, pos, d);
                    self.block_entity_changed_locked(g, dim, pos, interner);
                }
                self.cmd_success(
                    g,
                    src_eid,
                    Text::tr(
                        "commands.setblock.success",
                        vec![Text::arg(x), Text::arg(y), Text::arg(z)],
                    ),
                    true,
                );
            }
            None if data.as_ref().is_some_and(|d| self.gives_data(g, dim, pos, d)) || cleared => {
                let at = [x, y, z].map(|v| Text::arg(v)).to_vec();
                self.cmd_success(g, src_eid, Text::tr("commands.setblock.success", at), true);
            }
            None => self.cmd_failure(g, src_eid, Text::tr("commands.setblock.failed", vec![])),
        }
    }

    /// A block that stays what it is may still get other data; whether anything changed.
    fn gives_data(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, d: &super::nbt::Compound) -> bool {
        let now = |g: &TenantInner| super::entity_nbt::be_nbt(g, dim, pos).map(|c| super::nbt::compact(&super::nbt::Tag::Compound(c)));
        let old = now(g);
        self.set_block_entity(g, dim, pos, d) && now(g) != old
    }

    #[allow(clippy::too_many_arguments)]
    fn cmd_fill(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str], tick: u64, interner: &SectionInterner) {
        if a.len() < 7 {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        }
        let (Some(p1), Some(p2)) = (parse_block_pos(&a[0..3], src), parse_block_pos(&a[3..6], src)) else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.pos3d.incomplete", vec![]), line, line.len()));
            return;
        };
        let (state, data) = match split_data(a[6]).and_then(|(s, d)| Ok((parse_state(s)?, d))) {
            Ok(s) => s,
            Err(e) => {
                self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                return;
            }
        };
        for p in [p1, p2] {
            if let Err(e) = self.loaded_pos(g, src.dim, BlockPos::new(p.0, p.1, p.2)) {
                self.cmd_failure(g, src_eid, e);
                return;
            }
        }
        let explicit = explicit_properties(a[6]);
        let mode = a.get(7).copied().unwrap_or("replace");
        let filter = if mode == "replace" {
            match a.get(8) {
                Some(f) if *f != "strict" => match BlockPredicate::parse(f) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                        return;
                    }
                },
                _ => None,
            }
        } else {
            None
        };
        let strict = a.last() == Some(&"strict");
        let (lx, hx) = (p1.0.min(p2.0), p1.0.max(p2.0));
        let (ly, hy) = (p1.1.min(p2.1), p1.1.max(p2.1));
        let (lz, hz) = (p1.2.min(p2.2), p1.2.max(p2.2));
        let vol = (hx - lx + 1) as i64 * (hy - ly + 1) as i64 * (hz - lz + 1) as i64;
        let limit = g.rules(src.dim).get_int(GameRules::index_of("commandModificationBlockLimit").unwrap_or(26)) as i64;
        if vol > limit {
            self.cmd_failure(
                g,
                src_eid,
                Text::tr("commands.fill.toobig", vec![Text::arg(limit), Text::arg(vol)]),
            );
            return;
        }
        self.visit_maps(g, src.dim, BlockPos::new(p1.0, p1.1, p1.2), BlockPos::new(p2.0, p2.1, p2.2));
        let dim = src.dim;
        let air = atomic_world::blocks::AIR;
        let mut changed: Vec<(BlockPos, u16, u16)> = Vec::new();
        let mut count: i64 = 0;
        // BlockPos.betweenClosed: x fastest, then y, then z.
        for bz in lz..=hz {
            for by in ly..=hy {
                for bx in lx..=hx {
                    let pos = BlockPos::new(bx, by, bz);
                    let cur = g.world_for_mut(dim).get_block(pos);
                    if let Some(f) = &filter {
                        if !f.test(cur) {
                            continue;
                        }
                    }
                    let edge = bx == lx || bx == hx || by == ly || by == hy || bz == lz || bz == hz;
                    let mut affected = false;
                    if mode == "destroy" {
                        affected = self.destroy_block(g, dim, pos, true, interner);
                    }
                    let target = match mode {
                        "keep" => (atomic_world::blocks::is_air(cur)).then_some(state),
                        "outline" => edge.then_some(state),
                        "hollow" => Some(if edge { state } else { air }),
                        _ => Some(state),
                    };
                    match target {
                        None => {
                            if affected {
                                count += 1;
                            }
                        }
                        Some(t) => {
                            let t = if strict { t } else { g.world_for_mut(dim).command_shape(pos, t, &explicit, tick, interner) };
                            match self.place_block_raw_locked(g, dim, pos, t, None, interner) {
                            Some(old) => {
                                if !strict {
                                    let ev = g.world_for_mut(dim).after_command_place(pos, old, t, tick, interner);
                                    self.broadcast_world_events_locked(g, dim, ev);
                                }
                                if let Some(d) = data.as_ref().filter(|_| t != air) {
                                    self.set_block_entity(g, dim, pos, d);
                                }
                                changed.push((pos, old, t));
                                count += 1;
                            }
                            None => {
                                if data.as_ref().is_some_and(|d| t != air && self.gives_data(g, dim, pos, d)) || affected {
                                    count += 1;
                                }
                            }
                        }
                        }
                    }
                }
            }
        }
        for (pos, old, _) in changed {
            if strict {
                g.block_changed(dim, pos);
            } else {
                let ev = g.world_for_mut(dim).command_update_neighbours(pos, old, tick, interner);
                self.broadcast_world_events_locked(g, dim, ev);
            }
        }
        if count == 0 {
            self.cmd_failure(g, src_eid, Text::tr("commands.fill.failed", vec![]));
        } else {
            g.result = Some(count as i32);
            self.cmd_success(g, src_eid, Text::tr("commands.fill.success", vec![Text::arg(count)]), true);
        }
    }

    /// `CloneCommands.clone`
    fn cmd_clone(&self, g: &mut TenantInner, src_eid: i32, src: &Source, a: &[&str], tick: u64, interner: &SectionInterner) -> Result<(), Text> {
        let unknown = || Text::tr("command.unknown.command", vec![]);
        let dim_of = |n: &str| g.dimension_named(n).ok_or_else(|| Text::tr("argument.dimension.invalid", vec![Text::lit(n)]));
        let (from, a) = if a.first() == Some(&"from") { (dim_of(a.get(1).ok_or_else(unknown)?)?, &a[2..]) } else { (src.dim, a) };
        if a.len() < 9 {
            return Err(unknown());
        }
        let (to, a) = if a[6] == "to" { (dim_of(a[7])?, [&a[..6], &a[8..]].concat()) } else { (src.dim, a.to_vec()) };
        let pos = |i: usize, dim: Dimension, g: &mut TenantInner| -> Result<BlockPos, Text> {
            let (x, y, z) = parse_block_pos(a.get(i..i + 3).ok_or_else(unknown)?, src).ok_or_else(unknown)?;
            self.loaded_pos(g, dim, BlockPos::new(x, y, z))
        };
        let (b, e, d) = (pos(0, from, g)?, pos(3, from, g)?, pos(6, to, g)?);
        let mut rest = &a[9..];
        let strict = rest.first() == Some(&"strict");
        rest = &rest[strict as usize..];
        let filter = if rest.first() == Some(&"filtered") { Some(BlockPredicate::parse(rest.get(1).ok_or_else(unknown)?)?) } else { None };
        let masked = rest.first() == Some(&"masked");
        let mode = rest.last().copied().unwrap_or("normal");
        let (lx, hx) = (b.x.min(e.x), b.x.max(e.x));
        let (ly, hy) = (b.y.min(e.y), b.y.max(e.y));
        let (lz, hz) = (b.z.min(e.z), b.z.max(e.z));
        let (sx, sy, sz) = (hx - lx, hy - ly, hz - lz);
        let meets = !(d.x > hx || d.x + sx < lx || d.y > hy || d.y + sy < ly || d.z > hz || d.z + sz < lz);
        if meets && from == to && !matches!(mode, "force" | "move") {
            return Err(Text::tr("commands.clone.overlap", vec![]));
        }
        let vol = (sx + 1) as i64 * (sy + 1) as i64 * (sz + 1) as i64;
        let limit = g.rules(src.dim).get_int(GameRules::index_of("commandModificationBlockLimit").unwrap_or(26)) as i64;
        if vol > limit {
            return Err(Text::tr("commands.clone.toobig", vec![Text::arg(limit), Text::arg(vol)]));
        }
        self.visit_maps(g, from, b, e);
        self.visit_maps(g, to, d, BlockPos::new(d.x + sx, d.y, d.z + sz));
        // Solid blocks first, then those with data, then the rest.
        let mut sorted: [Vec<(BlockPos, BlockPos, u16, Option<BlockEntityState>)>; 3] = Default::default();
        for bz in lz..=hz {
            for by in ly..=hy {
                for bx in lx..=hx {
                    let sp = BlockPos::new(bx, by, bz);
                    let st = g.world_for_mut(from).get_block(sp);
                    if masked && atomic_world::blocks::is_air(st) || filter.as_ref().is_some_and(|f| !f.test(st)) {
                        continue;
                    }
                    let dp = BlockPos::new(d.x + bx - lx, d.y + by - ly, d.z + bz - lz);
                    let be = g.block_entities.get(&(from, sp)).cloned();
                    let data = be.is_some() || g.block_entity_extra.contains_key(&(from, sp));
                    let k = if data { 1 } else { 2 * !atomic_data::state_props::full_block(st) as usize };
                    sorted[k].push((sp, dp, st, be));
                }
            }
        }
        let all: Vec<_> = sorted.into_iter().flatten().collect();
        let extra: Vec<_> = all.iter().map(|c| g.block_entity_extra.get(&(from, c.0)).cloned()).collect();
        let air = atomic_world::blocks::AIR;
        if mode == "move" {
            for (sp, ..) in &all {
                if let Some(old) = self.place_block_raw_locked(g, from, *sp, air, None, interner) {
                    self.finish_block_change_locked(g, from, *sp, old, air, tick, interner);
                }
            }
        }
        // Everything is replaced by barriers first, so every block counts as placed.
        let count = all.len();
        let mut changed = Vec::new();
        for ((_, dp, st, be), x) in all.into_iter().zip(extra) {
            if let Some(old) = self.place_block_raw_locked(g, to, dp, st, be, interner) {
                changed.push((dp, old, st));
            }
            if let Some(x) = x {
                g.block_entity_extra.insert((to, dp), x);
            }
        }
        for (pos, old, new) in changed.into_iter().rev() {
            if strict {
                g.block_changed(to, pos);
            } else {
                self.finish_block_change_locked(g, to, pos, old, new, tick, interner);
            }
        }
        if count == 0 {
            return Err(Text::tr("commands.clone.failed", vec![]));
        }
        g.result = Some(count as i32);
        self.cmd_success(g, src_eid, Text::tr("commands.clone.success", vec![Text::arg(count)]), true);
        Ok(())
    }
}
