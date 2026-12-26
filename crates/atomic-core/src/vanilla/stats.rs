//! What players have done, counted (`Stats`, `ServerStatsCounter`), and the scoreboard criteria that
//! follow it.

use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::build_packet;
use rustc_hash::{FxHashMap, FxHashSet};

pub const MINED: u8 = 0;
pub const CRAFTED: u8 = 1;
pub const USED: u8 = 2;
pub const BROKEN: u8 = 3;
pub const PICKED_UP: u8 = 4;
pub const DROPPED: u8 = 5;
pub const KILLED: u8 = 6;
pub const KILLED_BY: u8 = 7;
pub const CUSTOM: u8 = 8;

const TYPES: [&str; 9] = ["mined", "crafted", "used", "broken", "picked_up", "dropped", "killed", "killed_by", "custom"];

/// `BuiltInRegistries.CUSTOM_STAT` in its order.
pub const CUSTOM_STATS: [&str; 76] = [
    "leave_game",
    "play_time",
    "total_world_time",
    "time_since_death",
    "time_since_rest",
    "sneak_time",
    "walk_one_cm",
    "crouch_one_cm",
    "sprint_one_cm",
    "walk_on_water_one_cm",
    "fall_one_cm",
    "climb_one_cm",
    "fly_one_cm",
    "walk_under_water_one_cm",
    "minecart_one_cm",
    "boat_one_cm",
    "pig_one_cm",
    "happy_ghast_one_cm",
    "horse_one_cm",
    "aviate_one_cm",
    "swim_one_cm",
    "strider_one_cm",
    "jump",
    "drop",
    "damage_dealt",
    "damage_dealt_absorbed",
    "damage_dealt_resisted",
    "damage_taken",
    "damage_blocked_by_shield",
    "damage_absorbed",
    "damage_resisted",
    "deaths",
    "mob_kills",
    "animals_bred",
    "player_kills",
    "fish_caught",
    "talked_to_villager",
    "traded_with_villager",
    "eat_cake_slice",
    "fill_cauldron",
    "use_cauldron",
    "clean_armor",
    "clean_banner",
    "clean_shulker_box",
    "interact_with_brewingstand",
    "interact_with_beacon",
    "inspect_dropper",
    "inspect_hopper",
    "inspect_dispenser",
    "play_noteblock",
    "tune_noteblock",
    "pot_flower",
    "trigger_trapped_chest",
    "open_enderchest",
    "enchant_item",
    "play_record",
    "interact_with_furnace",
    "interact_with_crafting_table",
    "open_chest",
    "sleep_in_bed",
    "open_shulker_box",
    "open_barrel",
    "interact_with_blast_furnace",
    "interact_with_smoker",
    "interact_with_lectern",
    "interact_with_campfire",
    "interact_with_cartography_table",
    "interact_with_loom",
    "interact_with_stonecutter",
    "bell_ring",
    "raid_trigger",
    "raid_win",
    "interact_with_anvil",
    "interact_with_grindstone",
    "target_hit",
    "interact_with_smithing_table",
];

type Key = (u8, u16);

/// `ServerStatsCounter`
#[derive(Debug, Clone, Default)]
pub struct Stats {
    values: FxHashMap<Key, i32>,
    /// Changed since the client last asked.
    fresh: FxHashSet<Key>,
}

fn custom(name: &str) -> u16 {
    CUSTOM_STATS.iter().position(|n| *n == name).unwrap_or(0) as u16
}

fn value_name(k: Key) -> &'static str {
    match k.0 {
        MINED => atomic_data::block_def(k.1).name,
        CUSTOM => CUSTOM_STATS.get(k.1 as usize).copied().unwrap_or(""),
        KILLED | KILLED_BY => atomic_data::entity_def(k.1).map_or("", |d| d.name),
        _ => atomic_protocol::items::item_name(k.1 as i32),
    }
}

fn key_of(kind: &str, name: &str) -> Option<Key> {
    let t = TYPES.iter().position(|n| *n == kind)? as u8;
    let v = match t {
        MINED => atomic_data::block_id_by_name(name)?,
        CUSTOM => CUSTOM_STATS.iter().position(|n| *n == name)? as u16,
        KILLED | KILLED_BY => atomic_data::entity_id_by_name(name)?,
        _ => atomic_data::item_id_by_name(name)?,
    };
    Some((t, v))
}

impl Stats {
    fn add(&mut self, k: Key, n: i32) {
        let v = self.values.entry(k).or_default();
        *v = v.saturating_add(n);
        self.fresh.insert(k);
    }

    fn set(&mut self, k: Key, n: i32) {
        self.values.insert(k, n);
        self.fresh.insert(k);
    }

    pub fn get(&self, kind: u8, value: u16) -> i32 {
        self.values.get(&(kind, value)).copied().unwrap_or(0)
    }

    pub fn custom(&self, name: &str) -> i32 {
        self.get(CUSTOM, custom(name))
    }

    /// `type`, `value` and count, by name so that saves outlive a change of ids.
    pub fn save(&self) -> Vec<(String, i32)> {
        let mut l: Vec<_> = self.values.iter().map(|(k, n)| (format!("{}:{}", TYPES[k.0 as usize], value_name(*k)), *n)).collect();
        l.sort();
        l
    }

    /// Everything counts as news for a client that has just joined.
    pub fn load(l: &[(String, i32)]) -> Self {
        let mut s = Stats::default();
        for (k, n) in l {
            if let Some(k) = k.split_once(':').and_then(|(a, b)| key_of(a, b)) {
                s.set(k, *n);
            }
        }
        s
    }
}

/// `Player.tick`: time goes by.
pub fn tick(p: &mut ConnectedPlayer) {
    let s = &mut p.adv.stats;
    s.add((CUSTOM, 1), 1);
    s.add((CUSTOM, 2), 1);
    if !p.vitals.is_dead {
        s.add((CUSTOM, 3), 1);
    }
    if p.vitals.is_sneaking {
        s.add((CUSTOM, 5), 1);
    }
    if p.sleep.bed.is_none() {
        s.add((CUSTOM, 4), 1);
    }
}

impl TenantRuntime {
    /// `ServerPlayer.awardStat`
    pub(crate) fn award_stat(&self, g: &mut TenantInner, eid: i32, kind: u8, value: u16, n: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        p.adv.stats.add((kind, value), n);
        if g.scoreboard.objectives.iter().any(|o| o.criteria.contains(':')) {
            let who = g.players[&eid].username.clone();
            let c = format!("minecraft.{}:minecraft.{}", TYPES[kind as usize], value_name((kind, value)));
            self.criterion_score(g, &who, &c, |v| v.wrapping_add(n));
        }
    }

    pub(crate) fn award_custom(&self, g: &mut TenantInner, eid: i32, name: &str, n: i32) {
        self.award_stat(g, eid, CUSTOM, custom(name), n);
    }

    /// `Stats.ITEM_USED`
    pub(crate) fn award_used(&self, g: &mut TenantInner, eid: i32, s: &ItemStack) {
        if !s.is_empty() {
            self.award_stat(g, eid, USED, s.item_id as u16, 1);
        }
    }

    /// `ServerPlayer.resetStat`
    pub(crate) fn reset_custom(&self, g: &mut TenantInner, eid: i32, name: &str) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        p.adv.stats.set((CUSTOM, custom(name)), 0);
        let who = p.username.clone();
        self.criterion_score(g, &who, &format!("minecraft.custom:minecraft.{name}"), |_| 0);
    }

    /// `ServerStatsCounter.sendStats`
    pub(crate) fn send_stats(&self, g: &mut TenantInner, eid: i32) {
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&eid) else { return };
        let s = &mut p.adv.stats;
        let mut l: Vec<Key> = std::mem::take(&mut s.fresh).into_iter().collect();
        l.sort_unstable();
        let pkt = build_packet(play_cb::AWARD_STATS, comp, |w| {
            w.write_varint(l.len() as i32);
            for k in l {
                w.write_varint(k.0 as i32);
                w.write_varint(k.1 as i32);
                w.write_varint(s.get(k.0, k.1));
            }
        });
        let _ = p.tx.try_send(pkt);
    }

    /// `Stats.ITEM_DROPPED` and `Stats.DROP`
    pub(crate) fn award_dropped(&self, g: &mut TenantInner, eid: i32, s: &ItemStack) {
        if !s.is_empty() {
            self.award_stat(g, eid, DROPPED, s.item_id as u16, s.count as i32);
            self.award_custom(g, eid, "drop", 1);
        }
    }

    /// The scores and counts of `ServerPlayer.die`.
    pub(crate) fn count_death(&self, g: &mut TenantInner, eid: i32, attacker: Option<i32>) {
        let now = g.meta.world_age.max(0) as u64;
        let Some(p) = g.players.get(&eid) else { return };
        let who = p.username.clone();
        // getKillCredit
        let by = attacker.or_else(|| p.last_hurt_by.filter(|(_, t)| now.saturating_sub(*t) <= 100).map(|b| b.0));
        self.criterion_score(g, &who, "deathCount", |v| v + 1);
        if let Some(by) = by {
            let kind = g
                .mobs
                .iter()
                .find(|m| m.entity_id == by)
                .map(|m| m.entity_type_id)
                .or(g.players.contains_key(&by).then_some(atomic_protocol::PLAYER_ENTITY_TYPE_ID as u16));
            if let Some(k) = kind {
                self.award_stat(g, eid, KILLED_BY, k, 1);
            }
            self.award_kill(g, by, Some(eid));
            if Some(by) == attacker && by != eid {
                self.award_stat(g, by, KILLED, atomic_protocol::PLAYER_ENTITY_TYPE_ID as u16, 1);
            }
        }
        self.award_custom(g, eid, "deaths", 1);
        self.reset_custom(g, eid, "time_since_death");
        self.reset_custom(g, eid, "time_since_rest");
    }

    /// `ServerPlayer.awardKillScore`, for the one who gets the credit for a death.
    pub(crate) fn award_kill(&self, g: &mut TenantInner, killer: i32, victim: Option<i32>) {
        let Some(name) = g.players.get(&killer).map(|p| p.username.clone()) else { return };
        if victim == Some(killer) {
            return;
        }
        self.criterion_score(g, &name, "totalKillCount", |v| v + 1);
        let other = victim.and_then(|v| g.players.get(&v)).map(|p| p.username.clone());
        if let Some(other) = other {
            self.award_custom(g, killer, "player_kills", 1);
            self.criterion_score(g, &name, "playerKillCount", |v| v + 1);
            // handleTeamKill
            let color = |g: &TenantInner, who: &str| {
                let c = g.state.team_of(who)?.color as usize;
                super::server_state::FORMATS[..16].get(c).copied()
            };
            if let Some(c) = color(g, &other) {
                self.criterion_score(g, &name, &format!("teamkill.{c}"), |v| v + 1);
            }
            if let Some(c) = color(g, &name) {
                self.criterion_score(g, &other, &format!("killedByTeam.{c}"), |v| v + 1);
            }
        } else {
            self.award_custom(g, killer, "mob_kills", 1);
        }
    }

    /// `ServerPlayer.checkMovementStatistics`: how far somebody got, and how hungry it made them.
    pub(crate) fn moved(&self, g: &mut TenantInner, eid: i32, d: [f64; 3]) {
        if d == [0.0; 3] || g.vehicle_of(eid).is_some() {
            return;
        }
        let (water, eyes) = self.water_contact(g, eid);
        let Some(p) = g.players.get(&eid) else { return };
        let cm = |v: f64| (v.sqrt() as f32 * 100.0).round() as i32;
        let (full, flat) = (cm(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]), cm(d[0] * d[0] + d[2] * d[2]));
        let sprints = p.vitals.is_sprinting;
        let climbs = g.world_for(p.dimension).is_some_and(|w| {
            let at = atomic_protocol::types::BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
            p.gamemode != 3 && atomic_world::vredstone::tagged(w.get_block(at), "climbable")
        });
        let (name, n, cost) = if p.pose == 3 && sprints && water {
            ("swim_one_cm", full, 0.01)
        } else if eyes {
            ("walk_under_water_one_cm", full, 0.01)
        } else if water {
            ("walk_on_water_one_cm", flat, 0.01)
        } else if climbs {
            ("climb_one_cm", if d[1] > 0.0 { (d[1] * 100.0).round() as i32 } else { 0 }, 0.0)
        } else if p.on_ground {
            if sprints {
                ("sprint_one_cm", flat, 0.1)
            } else if p.vitals.is_sneaking {
                ("crouch_one_cm", flat, 0.0)
            } else {
                ("walk_one_cm", flat, 0.0)
            }
        } else if p.is_gliding {
            ("aviate_one_cm", full, 0.0)
        } else {
            ("fly_one_cm", if flat > 25 { flat } else { 0 }, 0.0)
        };
        if n <= 0 {
            return;
        }
        let hungry = matches!(p.gamemode, 0 | 2);
        self.award_custom(g, eid, name, n);
        if cost > 0.0 && hungry {
            if let Some(p) = g.players.get_mut(&eid) {
                p.vitals.add_exhaustion(cost * n as f32 * 0.01);
            }
        }
    }

    /// `ServerPlayer.checkRidingStatistics`
    pub(crate) fn rode(&self, g: &mut TenantInner, eid: i32, d: [f64; 3]) {
        if d == [0.0; 3] {
            return;
        }
        let Some(kind) = g.vehicle_of(eid).and_then(|v| super::riding::body(g, v)).map(|b| b.kind) else { return };
        let name = match kind {
            k if k.ends_with("minecart") => "minecart_one_cm",
            k if k.ends_with("_boat") || k.ends_with("_raft") => "boat_one_cm",
            "pig" => "pig_one_cm",
            "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "llama" | "trader_llama" | "camel" => "horse_one_cm",
            "strider" => "strider_one_cm",
            "happy_ghast" => "happy_ghast_one_cm",
            _ => return,
        };
        let n = (d.iter().map(|v| v * v).sum::<f64>().sqrt() as f32 * 100.0).round() as i32;
        self.award_custom(g, eid, name, n);
    }

    /// Statistics of using an item on a block (`useItemOn` of the blocks).
    pub(crate) fn used_on_block(&self, g: &mut TenantInner, eid: i32, block: &str, s: &ItemStack) {
        let item = super::use_item::name_of(s);
        let own = match block {
            _ if block.ends_with("cauldron") => match item {
                "water_bucket" | "lava_bucket" | "powder_snow_bucket" => Some("fill_cauldron"),
                "bucket" | "glass_bottle" | "potion" => Some("use_cauldron"),
                i if i.ends_with("shulker_box") => return self.award_custom(g, eid, "clean_shulker_box", 1),
                i if i.ends_with("_banner") => return self.award_custom(g, eid, "clean_banner", 1),
                _ => return self.award_custom(g, eid, "clean_armor", 1),
            },
            "campfire" | "soul_campfire" => return self.award_custom(g, eid, "interact_with_campfire", 1),
            "flower_pot" => return self.award_custom(g, eid, "pot_flower", 1),
            "jukebox" => return self.award_custom(g, eid, "play_record", 1),
            "lectern" | "respawn_anchor" | "redstone_ore" | "deepslate_redstone_ore" => return,
            _ if block.contains("candle") => return,
            _ => None,
        };
        if let Some(o) = own {
            self.award_custom(g, eid, o, 1);
        }
        self.award_used(g, eid, s);
    }

    /// Statistics of using a block with nothing in particular (`useWithoutItem`).
    pub(crate) fn used_block(&self, g: &mut TenantInner, eid: i32, block: &str) {
        let name = match block {
            "note_block" => "tune_noteblock",
            "bell" => "bell_ring",
            _ if block == "cake" || block.ends_with("candle_cake") => "eat_cake_slice",
            _ => return,
        };
        self.award_custom(g, eid, name, 1);
    }

    /// Statistics of opening the screen of a block.
    pub(crate) fn opened(&self, g: &mut TenantInner, eid: i32, block: &str) {
        if matches!(block, "chest" | "trapped_chest" | "barrel" | "ender_chest") || block.ends_with("shulker_box") {
            self.anger_piglins(g, eid, false);
        }
        let name = match block {
            "crafting_table" | "furnace" | "blast_furnace" | "smoker" | "beacon" | "lectern" | "smithing_table" | "grindstone" | "stonecutter" | "loom"
            | "cartography_table" => return self.award_custom(g, eid, &format!("interact_with_{block}"), 1),
            "brewing_stand" => "interact_with_brewingstand",
            "anvil" | "chipped_anvil" | "damaged_anvil" => "interact_with_anvil",
            "ender_chest" => "open_enderchest",
            "chest" => "open_chest",
            "trapped_chest" => "trigger_trapped_chest",
            "barrel" => "open_barrel",
            "hopper" => "inspect_hopper",
            "dispenser" => "inspect_dispenser",
            "dropper" => "inspect_dropper",
            b if b.ends_with("shulker_box") => "open_shulker_box",
            _ => return,
        };
        self.award_custom(g, eid, name, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_by_name() {
        let mut s = Stats::default();
        s.add(key_of("mined", "stone").unwrap(), 3);
        s.add((CUSTOM, custom("jump")), 2);
        s.add((CUSTOM, custom("jump")), i32::MAX);
        let l = s.save();
        assert_eq!(l, [("custom:jump".to_string(), i32::MAX), ("mined:stone".to_string(), 3)]);
        assert_eq!(Stats::load(&l).custom("jump"), i32::MAX);
        assert_eq!(custom("time_since_rest"), 4);
    }
}
