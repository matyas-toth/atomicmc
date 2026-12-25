//! `BrushItem` and `BrushableBlockEntity`: sweeping the sand off what lies hidden in it.

use super::cmd_data::item_from_nbt;
use super::drops::who;
use super::entity_nbt::{be_nbt, item_nbt};
use super::nbt::Tag;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::block_state::with_property;
use atomic_data::{is_instance, BlockClass as C};
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::ClipFluid;
use atomic_world::vredstone as eng;
use atomic_world::section::SectionInterner;
use atomic_world::Dimension;

/// How far somebody got with a block.
#[derive(Debug, Clone, Copy, Default)]
pub struct Brushing {
    count: u8,
    resets_at: i64,
    cools_until: i64,
    pub face: Option<u8>,
}

impl Brushing {
    /// `getCompletionState`
    fn stage(&self) -> u8 {
        match self.count {
            0 => 0,
            1 | 2 => 1,
            3..=5 => 2,
            _ => 3,
        }
    }
}

const STAGES: [&str; 4] = ["0", "1", "2", "3"];

impl TenantRuntime {
    /// `BrushItem.useOn`
    pub(crate) fn starts_brushing(&self, g: &mut TenantInner, eid: i32, hand: u8) {
        if self.player_pick(g, eid, ClipFluid::None).is_some() {
            self.start_using(g, eid, hand);
        }
    }

    /// `BrushItem.onUseTick`; `used` counts the ticks from one.
    pub(crate) fn brush_tick(&self, g: &mut TenantInner, eid: i32, hand: u8, used: i32, interner: &SectionInterner) {
        let Some(h) = self.player_pick(g, eid, ClipFluid::None).filter(|_| used <= 201) else {
            self.stop_using(g, eid);
            return;
        };
        if used % 10 != 5 {
            return;
        }
        let dim = g.players[&eid].dimension;
        let st = g.world_for_mut(dim).get_block(h.pos);
        let name = atomic_data::block_def_for_state(st).name;
        let sound = match name {
            "suspicious_sand" => "item.brush.brushing.sand",
            "suspicious_gravel" => "item.brush.brushing.gravel",
            _ => "item.brush.brushing.generic",
        };
        let at = (h.pos.x as f64 + 0.5, h.pos.y as f64 + 0.5, h.pos.z as f64 + 0.5);
        g.play_sound(dim, at, sound, 4, 1.0, 1.0, Some(eid), self.compression());
        if is_instance(st, C::BrushableBlock) && self.brush(g, dim, h.pos, st, h.face, eid, hand, interner) {
            self.hurt_hand(g, eid, hand, 1);
        }
    }

    /// `BrushableBlockEntity.brush`; true when it is done.
    #[allow(clippy::too_many_arguments)]
    fn brush(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, face: u8, eid: i32, hand: u8, interner: &SectionInterner) -> bool {
        let now = g.meta.world_age;
        let b = g.block_entities.brushing.entry((dim, pos)).or_default();
        b.face.get_or_insert(face);
        b.resets_at = now + 40;
        if now < b.cools_until {
            return false;
        }
        b.cools_until = now + 10;
        let before = b.stage();
        b.count += 1;
        let (after, done) = (b.stage(), b.count >= 10);
        self.dig_out(g, dim, pos, eid, hand);
        if done {
            let side = g.block_entities.brushing.remove(&(dim, pos)).and_then(|b| b.face).unwrap_or(1);
            let item = g.block_entity_extra.get(&(dim, pos)).and_then(|e| e.get("item")).and_then(Tag::as_compound).and_then(item_from_nbt);
            if let Some(s) = item.filter(|s| !s.is_empty()) {
                let n = g.world_for_mut(dim).rand_int(21) as u8 + 10;
                let s = ItemStack { count: s.count.min(n), ..s };
                let d = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]][side as usize % 6];
                let at = [pos.x + d[0], pos.y + d[1], pos.z + d[2]].map(|v| v as f64 + 0.5);
                self.spawn_dropped_item_locked(g, dim, s, at[0], at[1] + 0.125, at[2]);
                if let Some(i) = g.dropped_items.last_mut() {
                    (i.vx, i.vy, i.vz, i.pickup_delay) = (0.0, 0.0, 0.0, 0);
                }
            }
            let st = g.world_for_mut(dim).get_block(pos);
            g.level_event(dim, 3008, pos, st as i32, false, self.compression());
            let plain = if atomic_data::block_def_for_state(st).name == "suspicious_sand" { "sand" } else { "gravel" };
            self.set_state(g, dim, interner, pos, atomic_data::default_state_by_name(plain).unwrap_or(0), 3);
            return true;
        }
        self.come_back_soon(g, dim, pos, st, interner);
        if before != after {
            self.set_state(g, dim, interner, pos, with_property(st, "dusted", STAGES[after as usize]).unwrap_or(st), 3);
        }
        false
    }

    fn come_back_soon(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, interner: &SectionInterner) {
        let id = atomic_data::state_to_block_id(st);
        self.world_act(g, dim, interner, |w, cx| eng::schedule_tick(w, cx, pos, id, 2, eng::prio::NORMAL));
    }

    /// `unpackLootTable`
    fn dig_out(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, eid: i32, hand: u8) {
        let Some(nbt) = be_nbt(g, dim, pos) else { return };
        let extra = g.block_entity_extra.entry((dim, pos)).or_default();
        let Some(table) = nbt.get("LootTable").and_then(Tag::as_str).filter(|t| !t.is_empty()) else {
            if let (Some(i), None) = (nbt.get("item"), extra.get("item")) {
                extra.put("item", i.clone());
            }
            return;
        };
        let seed = super::drops::seed_of(&nbt);
        // The world may still hold the table of a generated block.
        extra.put("LootTable", Tag::String(String::new()));
        extra.remove("LootTableSeed");
        let name = table.trim_start_matches("minecraft:").to_string();
        self.criterion(g, eid, "player_generates_container_loot", &|_, w, _| w["loot_table"].as_str().is_some_and(|t| t.trim_start_matches("minecraft:") == name));
        let tool = self.hand_item(g, eid, hand);
        let (Some(t), Some(w)) = (atomic_world::loot::table(&name), g.world_for(dim)) else { return };
        let p = atomic_world::loot::Params { world: Some(w), origin: Some(pos), this: who(g, eid), tool: Some(tool), ..Default::default() };
        let found = t.items(&p, &w.loot, seed).into_iter().next();
        if let Some(s) = found.filter(|s| !s.is_empty()) {
            g.block_entity_extra.entry((dim, pos)).or_default().put("item", Tag::Compound(item_nbt(&s)));
        }
        g.survival_dirty = true;
    }

    /// `BrushableBlockEntity.checkReset`
    pub(crate) fn brush_reset(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let now = g.meta.world_age;
        let st = g.world_for_mut(dim).get_block(pos);
        let Some(b) = g.block_entities.brushing.get_mut(&(dim, pos)) else { return };
        if !is_instance(st, C::BrushableBlock) {
            g.block_entities.brushing.remove(&(dim, pos));
            return;
        }
        let mut stage = None;
        if b.count != 0 && now >= b.resets_at {
            let before = b.stage();
            b.count = b.count.saturating_sub(2);
            stage = Some(b.stage()).filter(|s| *s != before);
            b.resets_at = now + 4;
        }
        let over = b.count == 0;
        if let Some(s) = stage {
            self.set_state(g, dim, interner, pos, with_property(st, "dusted", STAGES[s as usize]).unwrap_or(st), 3);
        }
        if over {
            g.block_entities.brushing.remove(&(dim, pos));
        } else {
            self.come_back_soon(g, dim, pos, st, interner);
        }
    }
}
