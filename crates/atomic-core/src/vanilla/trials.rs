//! Trial spawners, the items they drop when it gets ominous, and vaults (`TrialSpawner`,
//! `TrialSpawnerState`, `OminousItemSpawner`, `VaultBlockEntity`). What they know is kept as the
//! NBT of their block entities.

use super::nbt::{Compound, Tag};
use crate::mob::creaking::visual_hit;
use crate::mob::Rng;
use crate::mob_ai::GenericEntity;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_data::block_state::{get_property, with_property};
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::loot;
use atomic_world::sculk::Event;
use atomic_world::vredstone::{rel, Dir};
use atomic_world::Dimension;
use serde_json::Value;
use uuid::Uuid;

type Key = (Dimension, BlockPos);

fn data(g: &TenantInner, k: Key) -> Compound {
    g.block_entity_extra.get(&k).cloned().unwrap_or_default()
}

fn long(c: &Compound, k: &str) -> i64 {
    c.get(k).and_then(Tag::as_f64).unwrap_or(0.0) as i64
}

fn uuids(c: &Compound, k: &str) -> Vec<Uuid> {
    match c.get(k) {
        Some(Tag::List(l)) => l.iter().filter_map(|t| super::entity_state::uuid_from(Some(t))).collect(),
        _ => Vec::new(),
    }
}

/// Numbers that are nothing and empty lists are not kept.
fn keep_long(c: &mut Compound, k: &str, v: i64) {
    if v == 0 {
        c.remove(k);
    } else {
        c.put(k, Tag::Long(v));
    }
}

fn keep_uuids(c: &mut Compound, k: &str, l: &[Uuid]) {
    if l.is_empty() {
        c.remove(k);
    } else {
        c.put(k, Tag::List(l.iter().map(|u| super::entity_nbt::uuid_tag(*u)).collect()));
    }
}

fn mid(p: BlockPos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

/// `BlockPos.asLong`
fn packed(p: BlockPos) -> i64 {
    (p.x as i64 & 0x3FF_FFFF) << 38 | (p.z as i64 & 0x3FF_FFFF) << 12 | (p.y as i64 & 0xFFF)
}

fn block_of(p: [f64; 3]) -> BlockPos {
    BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
}

/// `PlayerDetector`: players around a block, only those it sees if asked.
fn detect(g: &TenantInner, (dim, pos): Key, range: f64, creative: bool, sight: bool) -> Vec<Uuid> {
    let near = |p: &&ConnectedPlayer| {
        let b = block_of([p.x, p.y, p.z]);
        let d2 = ((b.x - pos.x) as f64).powi(2) + ((b.y - pos.y) as f64).powi(2) + ((b.z - pos.z) as f64).powi(2);
        p.dimension == dim && d2 < range * range && p.gamemode != 3 && (creative || p.gamemode != 1)
    };
    let seen = |p: &&ConnectedPlayer| {
        !sight || g.world_for(dim).is_some_and(|w| {
            let eye = [p.x, p.y + super::player_move::dims(p).2, p.z];
            visual_hit(w, eye, mid(pos)).is_none_or(|h| h == pos)
        })
    };
    g.players.values().filter(near).filter(seen).map(|p| p.uuid).collect()
}

/// Something out of a list with weights
fn pick<'a>(l: &'a Value, r: &mut Rng) -> Option<&'a Value> {
    let weight = |v: &Value| v["weight"].as_i64().unwrap_or(1) as i32;
    let l = l.as_array()?;
    let total: i32 = l.iter().map(weight).sum();
    if total <= 0 {
        return None;
    }
    let mut n = r.int(total);
    l.iter()
        .find(|v| {
            n -= weight(v);
            n < 0
        })
        .map(|v| &v["data"])
}

/// `TrialSpawnerConfig`: by its name in the registry or written out
fn config(c: &Compound, ominous: bool) -> Value {
    match c.get(if ominous { "ominous_config" } else { "normal_config" }) {
        Some(Tag::String(s)) => atomic_world::vdata::get(&format!("trial_spawner/{}", s.trim_start_matches("minecraft:"))).cloned().unwrap_or(Value::Null),
        Some(t) => super::cmd_execute::json(t),
        None => Value::Null,
    }
}

struct Config(Value);

impl Config {
    fn num(&self, k: &str, d: f64) -> f64 {
        self.0[k].as_f64().unwrap_or(d)
    }

    fn pause(&self) -> i64 {
        self.num("ticks_between_spawn", 40.0) as i64
    }

    /// `calculateTargetTotalMobs`, `calculateTargetSimultaneousMobs`
    fn target(&self, k: &str, d: (f64, f64), more: usize) -> i64 {
        (self.num(k, d.0) as f32 + self.num(&format!("{k}_added_per_player"), d.1) as f32 * more as f32).floor() as i64
    }

    fn potentials(&self) -> bool {
        self.0["spawn_potentials"].as_array().is_some_and(|l| !l.is_empty())
    }

    fn eject(&self, r: &mut Rng) -> Option<String> {
        if self.0["loot_tables_to_eject"].is_null() {
            let l = ["spawners/trial_chamber/consumables", "spawners/trial_chamber/key"];
            return Some(l[r.int(2) as usize].into());
        }
        pick(&self.0["loot_tables_to_eject"], r)?.as_str().map(str::to_string)
    }
}

impl TenantRuntime {
    fn trial_rng(&self, g: &mut TenantInner, dim: Dimension) -> Rng {
        Rng(g.world_for_mut(dim).rand_u64())
    }

    /// `TrialSpawner.tickServer`
    pub(crate) fn tick_trial_spawner(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let k = (dim, pos);
        let st = g.world_for_mut(dim).get_block(pos);
        let Some(state) = get_property(st, "trial_spawner_state") else { return };
        let now = g.meta.world_age;
        let mut c = data(g, k);
        let was = c.clone();
        let mut ominous = get_property(st, "ominous") == Some("true");
        let active = Config(config(&c, ominous));
        // shouldMobBeUntracked
        let mut mobs = uuids(&c, "current_mobs");
        if !mobs.is_empty() {
            let n = mobs.len();
            mobs.retain(|u| {
                g.mobs.iter().find(|m| m.uuid == *u).is_some_and(|m| {
                    let b = block_of([m.x, m.y, m.z]);
                    let d2 = (b.x - pos.x).pow(2) + (b.y - pos.y).pow(2) + (b.z - pos.z).pow(2);
                    m.dimension == dim && m.health > 0.0 && d2 <= 47 * 47
                })
            });
            if mobs.len() < n {
                keep_uuids(&mut c, "current_mobs", &mobs);
                keep_long(&mut c, "next_mob_spawns_at", now + active.pause());
            }
        }
        let can = g.difficulty(dim) != 0 && g.rules(dim).get_bool(super::gamerules::rule::DO_MOB_SPAWNING);
        let forget = |c: &mut Compound| {
            for k in ["registered_players", "total_mobs_spawned", "next_mob_spawns_at", "cooldown_ends_at"] {
                c.remove(k);
            }
        };
        let cooldown = c.get("target_cooldown_length").and_then(Tag::as_f64).unwrap_or(36000.0) as i64;
        let next = match state {
            "inactive" => if self.next_spawn(g, k, &mut c, &active) { "waiting_for_players" } else { state },
            "waiting_for_players" => {
                if !can {
                    forget(&mut c);
                    state
                } else if !self.next_spawn(g, k, &mut c, &active) && !active.potentials() {
                    "inactive"
                } else {
                    self.detect_players(g, k, &mut c, state, &mut ominous);
                    if uuids(&c, "registered_players").is_empty() { state } else { "active" }
                }
            }
            "active" => {
                if !can {
                    forget(&mut c);
                    "waiting_for_players"
                } else if !self.next_spawn(g, k, &mut c, &active) && !active.potentials() {
                    "inactive"
                } else {
                    let more = uuids(&c, "registered_players").len().saturating_sub(1);
                    self.detect_players(g, k, &mut c, state, &mut ominous);
                    if ominous {
                        self.ominous_item(g, k, &mut c);
                    }
                    let mobs = uuids(&c, "current_mobs");
                    let spawned = long(&c, "total_mobs_spawned");
                    if spawned >= active.target("total_mobs", (6.0, 2.0), more) {
                        if mobs.is_empty() {
                            keep_long(&mut c, "cooldown_ends_at", now + cooldown);
                            c.remove("total_mobs_spawned");
                            c.remove("next_mob_spawns_at");
                            "waiting_for_reward_ejection"
                        } else {
                            state
                        }
                    } else {
                        let room = (mobs.len() as i64) < active.target("simultaneous_mobs", (2.0, 1.0), more);
                        if now >= long(&c, "next_mob_spawns_at") && room {
                            self.trial_mob(g, k, &mut c, ominous);
                        }
                        state
                    }
                }
            }
            "waiting_for_reward_ejection" => {
                if now as f32 >= (long(&c, "cooldown_ends_at") - cooldown) as f32 + 40.0 {
                    self.sound_at(g, dim, pos, "block.trial_spawner.open_shutter");
                    "ejecting_reward"
                } else {
                    state
                }
            }
            "ejecting_reward" => {
                let mut players = uuids(&c, "registered_players");
                if (now - (long(&c, "cooldown_ends_at") - cooldown)) as f32 % 30.0 != 0.0 {
                    state
                } else if players.is_empty() {
                    self.sound_at(g, dim, pos, "block.trial_spawner.close_shutter");
                    c.remove("ejecting_loot_table");
                    "cooldown"
                } else {
                    if c.get("ejecting_loot_table").is_none() {
                        let mut r = self.trial_rng(g, dim);
                        if let Some(t) = active.eject(&mut r) {
                            c.put("ejecting_loot_table", Tag::String(format!("minecraft:{}", t.trim_start_matches("minecraft:"))));
                        }
                    }
                    if let Some(t) = c.get("ejecting_loot_table").and_then(Tag::as_str) {
                        let l = self.roll_plain(g, dim, t, 0);
                        if !l.is_empty() {
                            for s in l {
                                self.spit_up(g, dim, pos, s);
                            }
                            g.level_event(dim, 3014, pos, 0, false, self.compression());
                        }
                    }
                    players.remove(0);
                    keep_uuids(&mut c, "registered_players", &players);
                    state
                }
            }
            "cooldown" => {
                self.detect_players(g, k, &mut c, state, &mut ominous);
                if !uuids(&c, "registered_players").is_empty() {
                    c.remove("total_mobs_spawned");
                    c.remove("next_mob_spawns_at");
                    "active"
                } else if now >= long(&c, "cooldown_ends_at") {
                    self.set_trial(g, k, "ominous", "false");
                    c.remove("current_mobs");
                    c.remove("spawn_data");
                    forget(&mut c);
                    "waiting_for_players"
                } else {
                    state
                }
            }
            _ => state,
        };
        if c != was {
            g.block_entity_extra.insert(k, c);
            g.survival_dirty = true;
        }
        if next != state {
            self.set_trial(g, k, "trial_spawner_state", next);
        }
    }

    fn set_trial(&self, g: &mut TenantInner, (dim, pos): Key, prop: &str, value: &str) {
        let interner = self.interner.clone();
        let st = g.world_for_mut(dim).get_block(pos);
        if let Some(ns) = with_property(st, prop, value).filter(|n| *n != st) {
            self.set_state(g, dim, &interner, pos, ns, 3);
        }
    }

    /// `TrialSpawner.overrideEntityToSpawn`: a spawn egg was used on it, and it starts over.
    pub(crate) fn set_trial_spawner(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, kind: &str) {
        let k = (dim, pos);
        let mut c = data(g, k);
        // The mob that turns inside stays the old one until the block is loaded again, and with one there it soon waits
        // for players.
        let turns = c.get("spawn_data").and_then(Tag::as_compound).and_then(|d| d.get("entity")).and_then(Tag::as_compound).is_some_and(|e| e.get("id").is_some());
        for gone in ["spawn_data", "registered_players", "current_mobs", "cooldown_ends_at", "next_mob_spawns_at", "total_mobs_spawned"] {
            c.remove(gone);
        }
        let mut entity = Compound::new();
        entity.put("id", Tag::String(format!("minecraft:{kind}")));
        let mut spawn = Compound::new();
        spawn.put("entity", Tag::Compound(entity));
        let mut only = Compound::new();
        only.put("data", Tag::Compound(spawn));
        only.put("weight", Tag::Int(1));
        for key in ["normal_config", "ominous_config"] {
            // One of the registry is written out, to be changed for this spawner alone.
            let mut conf = match c.get(key) {
                Some(Tag::Compound(own)) => own.clone(),
                Some(_) => written_out(&config(&c, key == "ominous_config")),
                None => Compound::new(),
            };
            conf.put("spawn_potentials", Tag::List(vec![Tag::Compound(only.clone())]));
            // `TrialSpawnerConfig.DIRECT_CODEC`, which writes the last one first
            const ORDER: [&str; 9] = [
                "spawn_range", "total_mobs", "simultaneous_mobs", "total_mobs_added_per_player", "simultaneous_mobs_added_per_player",
                "ticks_between_spawn", "spawn_potentials", "loot_tables_to_eject", "items_to_drop_when_ominous",
            ];
            let mut sorted = Compound::new();
            for k in ORDER.into_iter().rev() {
                if let Some(v) = conf.remove(k) {
                    sorted.put(k, v);
                }
            }
            c.put(key, Tag::Compound(sorted).copied());
        }
        g.block_entity_extra.insert(k, c);
        g.block_entities.entry(k).or_insert(crate::inventory::BlockEntityState::Generic);
        self.set_trial(g, k, "trial_spawner_state", if turns { "waiting_for_players" } else { "inactive" });
        g.block_changed(dim, pos);
        g.survival_dirty = true;
    }

    /// `getOrCreateNextSpawnData`: whether there is anybody to spawn.
    fn next_spawn(&self, g: &mut TenantInner, (dim, pos): Key, c: &mut Compound, active: &Config) -> bool {
        if c.get("spawn_data").is_none() {
            let mut r = self.trial_rng(g, dim);
            let d = match pick(&active.0["spawn_potentials"], &mut r) {
                Some(v) => named(v),
                None => {
                    let mut c = Compound::new();
                    c.put("entity", Tag::Compound(Compound::new()));
                    Tag::Compound(c)
                }
            };
            c.put("spawn_data", d);
            g.block_changed(dim, pos);
        }
        let entity = c.get("spawn_data").and_then(Tag::as_compound).and_then(|d| d.get("entity")).and_then(Tag::as_compound);
        entity.is_some_and(|e| e.get("id").is_some_and(|i| i.as_str().is_some()))
    }

    /// `TrialSpawnerStateData.tryDetectPlayers`
    fn detect_players(&self, g: &mut TenantInner, k: Key, c: &mut Compound, state: &str, ominous: &mut bool) {
        let (dim, pos) = k;
        let now = g.meta.world_age;
        if packed(pos).wrapping_add(now) % 20 != 0 || state == "cooldown" && *ominous {
            return;
        }
        let range = c.get("required_player_range").and_then(Tag::as_f64).unwrap_or(14.0);
        let seen = detect(g, k, range, false, true);
        let mut turned = false;
        if !*ominous && !seen.is_empty() {
            let id = |n: &str| atomic_data::status_effect_by_name(n).map_or(u8::MAX, |d| d.id);
            let (trial, bad) = (id("trial_omen"), id("bad_omen"));
            let with = |g: &TenantInner, e: u8| {
                let l = seen.iter().filter_map(|u| g.players.values().find(|p| p.uuid == *u));
                l.filter(|p| p.vitals.effects.has(e)).map(|p| p.entity_id).collect::<Vec<_>>()
            };
            let who = with(g, trial).first().copied().map(|p| (p, false)).or(with(g, bad).last().copied().map(|p| (p, true)));
            if let Some((eid, change)) = who {
                if let Some(p) = g.players.get_mut(&eid) {
                    if change {
                        // transformBadOmenIntoTrialOmen
                        let level = p.vitals.effects.level(bad) as i32;
                        p.vitals.effects.remove(bad);
                        p.vitals.effects.add(trial, 0, 18_000 * level);
                    }
                    let eye = block_of([p.x, p.y + super::player_move::dims(p).2, p.z]);
                    g.level_event(dim, 3020, eye, 0, false, self.compression());
                }
                // applyOminous
                self.set_trial(g, k, "ominous", "true");
                g.level_event(dim, 3020, pos, 1, false, self.compression());
                (*ominous, turned) = (true, true);
                self.start_over(g, k, c);
            }
        }
        if state == "cooldown" && !turned {
            return;
        }
        let mut players = uuids(c, "registered_players");
        let l = if players.is_empty() { seen } else { detect(g, k, range, false, false) };
        let before = players.len();
        for u in l {
            if !players.contains(&u) {
                players.push(u);
            }
        }
        if players.len() > before {
            keep_uuids(c, "registered_players", &players);
            let at = (now + 40).max(long(c, "next_mob_spawns_at"));
            keep_long(c, "next_mob_spawns_at", at);
            if !turned {
                g.level_event(dim, if *ominous { 3019 } else { 3013 }, pos, players.len() as i32, false, self.compression());
            }
        }
    }

    /// `resetAfterBecomingOminous`
    fn start_over(&self, g: &mut TenantInner, (dim, pos): Key, c: &mut Compound) {
        let now = g.meta.world_age;
        for u in uuids(c, "current_mobs") {
            let Some(i) = g.mobs.iter().position(|m| m.uuid == u) else { continue };
            let m = &g.mobs[i];
            let at = block_of([m.x, m.y, m.z]);
            g.level_event(dim, 3012, at, 0, false, self.compression());
            g.mobs.remove(i);
        }
        let ominous = Config(config(c, true));
        if ominous.potentials() {
            c.remove("spawn_data");
        }
        c.remove("total_mobs_spawned");
        c.remove("current_mobs");
        keep_long(c, "next_mob_spawns_at", now + ominous.pause());
        keep_long(c, "cooldown_ends_at", now + 160);
        g.block_changed(dim, pos);
    }

    /// `TrialSpawner.spawnMob` and what follows when it worked
    fn trial_mob(&self, g: &mut TenantInner, k: Key, c: &mut Compound, ominous: bool) {
        let (dim, pos) = k;
        let conf = Config(config(c, ominous));
        let Some(d) = c.get("spawn_data").and_then(Tag::as_compound).cloned() else { return };
        let mut nbt = d.get("entity").and_then(Tag::as_compound).cloned().unwrap_or_default();
        let Some(kind) = nbt.remove("id").and_then(|t| t.as_str().map(|s| s.trim_start_matches("minecraft:").to_string())) else { return };
        let mut r = self.trial_rng(g, dim);
        let at = match nbt.remove("Pos") {
            Some(Tag::List(l)) if l.len() == 3 => [0, 1, 2].map(|i| l[i].as_f64().unwrap_or(0.0)),
            _ => {
                let range = conf.num("spawn_range", 4.0);
                let x = pos.x as f64 + (r.f64() - r.f64()) * range + 0.5;
                let y = (pos.y + r.int(3) - 1) as f64;
                [x, y, pos.z as f64 + (r.f64() - r.f64()) * range + 0.5]
            }
        };
        let none = Compound::new();
        let rules = d.get("custom_spawn_rules").and_then(Tag::as_compound).unwrap_or(&none);
        let sees = g.world_for(dim).is_some_and(|w| visual_hit(w, at, mid(pos)).is_none_or(|h| h == pos));
        if !sees || !self.spawner_position(g, dim, &kind, at, Some(rules)) || !self.may_spawn(g, &kind, dim, at, atomic_plugin_api::SpawnCause::Spawner) {
            return;
        }
        let before = g.mobs.len();
        if self.summon_entity(g, dim, &kind, (at[0], at[1], at[2]), &nbt).is_none() || g.mobs.len() <= before {
            return;
        }
        let m = &mut g.mobs[before];
        m.yaw = r.f32() * 360.0;
        m.ext_mut().persistence_required = true;
        let (id, uuid) = (m.entity_id, m.uuid);
        if let Some(e) = d.get("equipment") {
            self.equip_from(g, id, e);
        }
        let flame = ominous as i32;
        g.level_event(dim, 3011, pos, flame, false, self.compression());
        g.level_event(dim, 3012, block_of(at), flame, false, self.compression());
        g.game_event(dim, Event::EntityPlace, mid(block_of(at)), id, 0);
        let mut mobs = uuids(c, "current_mobs");
        mobs.push(uuid);
        keep_uuids(c, "current_mobs", &mobs);
        c.put("total_mobs_spawned", Tag::Int(long(c, "total_mobs_spawned") as i32 + 1));
        keep_long(c, "next_mob_spawns_at", g.meta.world_age + conf.pause());
        if let Some(v) = pick(&conf.0["spawn_potentials"], &mut r) {
            c.put("spawn_data", named(v));
            g.block_changed(dim, pos);
        }
    }

    /// `EquipmentUser.equip`
    fn equip_from(&self, g: &mut TenantInner, id: i32, e: &Tag) {
        let Some(e) = e.as_compound() else { return };
        let Some(i) = crate::mob::index_of(g, id) else { return };
        let dim = g.mobs[i].dimension;
        let Some(table) = e.get("loot_table").and_then(Tag::as_str) else { return };
        let chance = |slot: usize| match e.get("slot_drop_chances") {
            Some(Tag::Compound(l)) => l.get(super::equipment::SLOT_NAMES[slot]).and_then(Tag::as_f64),
            t => t.and_then(Tag::as_f64),
        };
        let mut taken = Vec::new();
        for s in self.roll_plain(g, dim, table, 0) {
            let slot = super::traits::equippable(&s).map_or(0, |e| e.slot);
            if taken.contains(&slot) {
                continue;
            }
            taken.push(slot);
            let m = &mut g.mobs[i];
            m.wear(slot, if slot >= 2 { ItemStack { count: 1, ..s } } else { s });
            if let Some(c) = chance(slot) {
                m.set_drop_chance(slot, c as f32);
            }
        }
    }

    /// A loot table that depends on nothing; `seed` 0 for the usual sequence
    fn roll_plain(&self, g: &mut TenantInner, dim: Dimension, table: &str, seed: i64) -> Vec<ItemStack> {
        g.world_for_mut(dim);
        let (Some(t), Some(w)) = (loot::table(table), g.world_for(dim)) else { return Vec::new() };
        t.items(&loot::Params { world: Some(w), ..Default::default() }, &w.loot, seed)
    }

    /// `DefaultDispenseItemBehavior.spawnItem(level, stack, 2, UP, ...)` over a block
    fn spit_up(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, s: ItemStack) {
        let mut r = self.trial_rng(g, dim);
        self.spawn_dropped_item_locked(g, dim, s, pos.x as f64 + 0.5, pos.y as f64 + 1.2 - 0.125, pos.z as f64 + 0.5);
        let _ = r.f64();
        let mut tri = |m: f64| m + 0.017_227_5 * 2.0 * (r.f64() - r.f64());
        let v = [tri(0.0), tri(0.2), tri(0.0)];
        if let Some(i) = g.dropped_items.last_mut() {
            (i.vx, i.vy, i.vz) = (v[0], v[1], v[2]);
        }
    }

    /// `spawnOminousOminousItemSpawner`
    fn ominous_item(&self, g: &mut TenantInner, k: Key, c: &mut Compound) {
        let (dim, pos) = k;
        let now = g.meta.world_age;
        if now < long(c, "cooldown_ends_at") {
            return;
        }
        let conf = Config(config(c, true));
        let table = conf.0["items_to_drop_when_ominous"].as_str().unwrap_or("spawners/trial_chamber/items_to_drop_when_ominous").to_string();
        // lowResolutionPosition
        let low = BlockPos::new((pos.x as f32 / 30.0).floor() as i32, (pos.y as f32 / 20.0).floor() as i32, (pos.z as f32 / 30.0).floor() as i32);
        let seed = (g.source_for(dim).seed as i64).wrapping_add(packed(low));
        let l = self.roll_plain(g, dim, &table, seed);
        let mut r = self.trial_rng(g, dim);
        let total: i32 = l.iter().map(|s| s.count as i32).sum();
        if total == 0 {
            return;
        }
        let mut n = r.int(total);
        let Some(s) = l.into_iter().find(|s| {
            n -= s.count as i32;
            n < 0
        }) else {
            return;
        };
        // calculatePositionToSpawnSpawner
        let range = c.get("required_player_range").and_then(Tag::as_f64).unwrap_or(14.0);
        let m = mid(pos);
        let near = |p: [f64; 3]| (0..3).map(|i| (p[i] - m[i]).powi(2)).sum::<f64>() <= range * range;
        let known = uuids(c, "registered_players");
        let players: Vec<([f64; 3], f64)> = g
            .players
            .values()
            .filter(|p| known.contains(&p.uuid) && !matches!(p.gamemode, 1 | 3) && !p.vitals.is_dead && near([p.x, p.y, p.z]))
            .map(|p| ([p.x, p.y, p.z], super::player_move::dims(p).1))
            .collect();
        if players.is_empty() {
            return;
        }
        let list = if r.int(2) == 1 {
            let own = uuids(c, "current_mobs");
            g.mobs.iter().filter(|m| own.contains(&m.uuid) && m.health > 0.0 && near([m.x, m.y, m.z])).map(|m| ([m.x, m.y, m.z], crate::mob::dims(m).1)).collect()
        } else {
            players
        };
        if list.is_empty() {
            return;
        }
        let (at, h) = list[r.int(list.len() as i32) as usize];
        let top = [at[0], at[1] + h as f32 as f64 + 2.0 + r.int(4) as f64, at[2]];
        let w = g.world_for_mut(dim);
        let hit = visual_hit(w, at, top).unwrap_or(block_of(top));
        let b = rel(hit, Dir::Down);
        if !atomic_data::collision_boxes(w.get_block(b)).is_empty() {
            return;
        }
        let at = mid(b);
        let mut nbt = Compound::new();
        nbt.put("item", Tag::Compound(super::entity_nbt::item_nbt(&ItemStack { count: 1, ..s })));
        nbt.put("spawn_item_after_ticks", Tag::Long(60 + r.int(61) as i64));
        g.generic_entities.push(GenericEntity {
            entity_id: self.alloc_entity_id(),
            uuid: Uuid::new_v4(),
            entity_type_id: atomic_data::entity_id_by_name("ominous_item_spawner").unwrap_or(0),
            dimension: dim,
            x: at[0],
            y: at[1],
            z: at[2],
            yaw: 0.0,
            pitch: 0.0,
            vel: [0.0; 3],
            age: 0,
            state: [0; 5],
            collided: false,
            nbt: Some(Box::new(nbt)),
        });
        let pitch = (r.f32() - r.f32()) * 0.2 + 1.0;
        g.play_sound(dim, (at[0], at[1], at[2]), "block.trial_spawner.spawn_item_begin", 4, 1.0, pitch, None, self.compression());
        keep_long(c, "cooldown_ends_at", now + 160);
    }

    /// `OminousItemSpawner.tickServer`; false when it is over.
    pub(crate) fn tick_ominous_item(&self, g: &mut TenantInner, i: usize) -> bool {
        let e = &mut g.generic_entities[i];
        e.age += 1;
        let (age, after) = (e.age as i64, e.value("spawn_item_after_ticks") as i64);
        let (id, dim, at) = (e.entity_id, e.dimension, [e.x, e.y, e.z]);
        let b = block_of(at);
        if age == after - 36 {
            g.play_sound(dim, (at[0], at[1], at[2]), "block.trial_spawner.about_to_spawn_item", 6, 1.0, 1.0, None, self.compression());
        }
        if age < after {
            return true;
        }
        let e = &g.generic_entities[i];
        let s = e.nbt.as_ref().and_then(|n| n.get("item")).and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt);
        if let Some(s) = s.filter(|s| !s.is_empty()) {
            if !self.shoot_down(g, dim, at, &s, id) {
                self.spawn_dropped_item_locked(g, dim, s, at[0], at[1], at[2]);
            }
            g.level_event(dim, 3021, b, 1, false, self.compression());
            g.game_event(dim, Event::EntityPlace, at, id, 0);
        }
        false
    }

    // -----------------------------------------------------------------------------------------
    // Vaults
    // -----------------------------------------------------------------------------------------

    /// `VaultBlockEntity.Server.tick`
    pub(crate) fn tick_vault(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let k = (dim, pos);
        let st = g.world_for_mut(dim).get_block(pos);
        let Some(state) = get_property(st, "vault_state") else { return };
        let now = g.meta.world_age;
        let was = data(g, k);
        let mut v = Vault::load(&was);
        if now % 20 == 0 && state == "active" {
            self.cycle_display(g, k, &mut v, state);
        }
        let (near, far) = (v.activation, v.deactivation);
        if now >= v.resumes {
            let next = match state {
                "inactive" => self.connect(g, k, &mut v, near),
                "active" => self.connect(g, k, &mut v, far),
                "unlocking" => {
                    v.resumes = now + 20;
                    "ejecting"
                }
                _ => match v.eject.pop() {
                    None => {
                        v.needed = 0;
                        self.connect(g, k, &mut v, far)
                    }
                    Some(s) => {
                        // ejectionProgress, before it is taken out
                        let left = v.eject.len() as f32 + 1.0;
                        let done = if v.needed == 1 { 1.0 } else { 1.0 - (left - 1.0) / (v.needed as f32 - 1.0) };
                        self.spit_up(g, dim, pos, s);
                        g.level_event(dim, 3017, pos, 0, false, self.compression());
                        let m = mid(pos);
                        g.play_sound(dim, (m[0], m[1], m[2]), "block.vault.eject_item", 4, 1.0, 0.8 + 0.4 * done, None, self.compression());
                        v.shown = v.eject.last().copied().unwrap_or(ItemStack::EMPTY);
                        v.resumes = now + 20;
                        "ejecting"
                    }
                },
            };
            if next != state {
                self.vault_turns(g, k, &mut v, state, next);
            }
        }
        self.keep_vault(g, k, &was, &v);
    }

    fn keep_vault(&self, g: &mut TenantInner, k: Key, was: &Compound, v: &Vault) {
        let mut c = was.clone();
        v.save(&mut c);
        if c != *was {
            if c.get("shared_data") != was.get("shared_data") {
                g.block_changed(k.0, k.1);
            }
            g.block_entity_extra.insert(k, c);
            g.survival_dirty = true;
        }
    }

    /// `updateStateForConnectedPlayers`
    fn connect(&self, g: &mut TenantInner, k: Key, v: &mut Vault, range: f64) -> &'static str {
        v.connect(g, k, range);
        v.resumes = g.meta.world_age + 20;
        if v.connected.is_empty() { "inactive" } else { "active" }
    }

    /// `setVaultState` with `VaultState.onTransition`
    fn vault_turns(&self, g: &mut TenantInner, k: Key, v: &mut Vault, from: &str, to: &str) {
        let (dim, pos) = k;
        self.set_trial(g, k, "vault_state", to);
        let st = g.world_for_mut(dim).get_block(pos);
        let ominous = (get_property(st, "ominous") == Some("true")) as i32;
        if from == "ejecting" {
            self.sound_at(g, dim, pos, "block.vault.close_shutter");
        }
        match to {
            "inactive" => {
                v.shown = ItemStack::EMPTY;
                g.level_event(dim, 3016, pos, ominous, false, self.compression());
            }
            "active" => {
                if v.shown.is_empty() {
                    self.cycle_display(g, k, v, "active");
                }
                g.level_event(dim, 3015, pos, ominous, false, self.compression());
            }
            "unlocking" => self.sound_at(g, dim, pos, "block.vault.insert_item"),
            _ => self.sound_at(g, dim, pos, "block.vault.open_shutter"),
        }
    }

    /// `cycleDisplayItemFromLootTable`
    fn cycle_display(&self, g: &mut TenantInner, (dim, pos): Key, v: &mut Vault, state: &str) {
        if v.key.is_empty() || state == "inactive" {
            v.shown = ItemStack::EMPTY;
            return;
        }
        let mut r = self.trial_rng(g, dim);
        let (Some(t), Some(w)) = (loot::table(v.display.as_ref().unwrap_or(&v.table)), g.world_for(dim)) else { return };
        let p = loot::Params { world: Some(w), origin: Some(pos), ..Default::default() };
        let l = t.items_with(&p, &mut atomic_world::worldgen::random::LegacyRandom::new(r.next() as i64));
        v.shown = if l.is_empty() { ItemStack::EMPTY } else { l[r.int(l.len() as i32) as usize] };
    }

    /// `tryInsertKey`; false when the vault is not awake.
    pub(crate) fn insert_key(&self, g: &mut TenantInner, eid: i32, hand: u8, dim: Dimension, pos: BlockPos, s: &ItemStack) -> bool {
        let k = (dim, pos);
        let st = g.world_for_mut(dim).get_block(pos);
        if s.is_empty() || get_property(st, "vault_state") != Some("active") {
            return false;
        }
        let was = data(g, k);
        let mut v = Vault::load(&was);
        if v.key.is_empty() {
            return true;
        }
        let Some(p) = g.players.get(&eid) else { return true };
        let (uuid, luck) = (p.uuid, super::living::player_attribute(p, "luck") as f32);
        let fits = ItemStack { count: v.key.count, ..*s } == v.key && s.count >= v.key.count;
        if !fits || v.rewarded.contains(&uuid) {
            let now = g.meta.world_age;
            let last = g.block_entities.vault_fails.get(&k).copied().unwrap_or(0);
            if now >= last + 15 {
                self.sound_at(g, dim, pos, if fits { "block.vault.reject_rewarded_player" } else { "block.vault.insert_item_fail" });
                g.block_entities.vault_fails.insert(k, now);
            }
            return true;
        }
        let this = super::drops::who(g, eid);
        let Some(t) = loot::table(&v.table) else { return true };
        let l = {
            let Some(w) = g.world_for(dim) else { return true };
            t.items(&loot::Params { world: Some(w), origin: Some(pos), tool: Some(*s), luck, this, ..Default::default() }, &w.loot, 0)
        };
        if l.is_empty() {
            return true;
        }
        self.award_used(g, eid, s);
        for _ in 0..v.key.count {
            self.consume_hand(g, eid, hand);
        }
        v.needed = l.len() as i32;
        v.eject = l;
        v.shown = v.eject.last().copied().unwrap_or(ItemStack::EMPTY);
        v.resumes = g.meta.world_age + 14;
        self.vault_turns(g, k, &mut v, "active", "unlocking");
        v.rewarded.push(uuid);
        if v.rewarded.len() > 128 {
            v.rewarded.remove(0);
        }
        v.connect(g, k, v.deactivation);
        self.keep_vault(g, k, &was, &v);
        true
    }
}

/// `VaultConfig`, `VaultServerData` and `VaultSharedData`
struct Vault {
    table: String,
    activation: f64,
    deactivation: f64,
    key: ItemStack,
    display: Option<String>,
    rewarded: Vec<Uuid>,
    resumes: i64,
    eject: Vec<ItemStack>,
    needed: i32,
    shown: ItemStack,
    connected: Vec<Uuid>,
}

impl Vault {
    fn load(c: &Compound) -> Vault {
        let none = Compound::new();
        let part = |k: &str| c.get(k).and_then(Tag::as_compound);
        let conf = part("config");
        let (sv, sh) = (part("server_data").unwrap_or(&none), part("shared_data").unwrap_or(&none));
        let item = |t: Option<&Tag>| t.and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt).unwrap_or(ItemStack::EMPTY);
        let text = |k: &str| conf.and_then(|c| c.get(k)).and_then(Tag::as_str).map(str::to_string);
        let num = |k: &str, d: f64| conf.and_then(|c| c.get(k)).and_then(Tag::as_f64).unwrap_or(d);
        Vault {
            table: text("loot_table").unwrap_or("chests/trial_chambers/reward".into()),
            activation: num("activation_range", 4.0),
            deactivation: num("deactivation_range", 4.5),
            key: match conf {
                Some(c) => item(c.get("key_item")),
                None => atomic_data::item_id_by_name("trial_key").map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, 1)),
            },
            display: text("override_loot_table_to_display"),
            rewarded: uuids(sv, "rewarded_players"),
            resumes: long(sv, "state_updating_resumes_at"),
            eject: match sv.get("items_to_eject") {
                Some(Tag::List(l)) => l.iter().map(|t| item(Some(t))).collect(),
                _ => Vec::new(),
            },
            needed: long(sv, "total_ejections_needed") as i32,
            shown: item(sh.get("display_item")),
            connected: uuids(sh, "connected_players"),
        }
    }

    fn save(&self, c: &mut Compound) {
        let nbt = |s: &ItemStack| Tag::Compound(super::entity_nbt::item_nbt(s));
        let mut take = |k: &str| match c.remove(k) {
            Some(Tag::Compound(c)) => c,
            _ => Compound::new(),
        };
        let (mut sv, mut sh) = (take("server_data"), take("shared_data"));
        keep_uuids(&mut sv, "rewarded_players", &self.rewarded);
        keep_long(&mut sv, "state_updating_resumes_at", self.resumes);
        sv.remove("items_to_eject");
        if !self.eject.is_empty() {
            sv.put("items_to_eject", Tag::List(self.eject.iter().map(nbt).collect()));
        }
        sv.remove("total_ejections_needed");
        if self.needed != 0 {
            sv.put("total_ejections_needed", Tag::Int(self.needed));
        }
        sh.remove("display_item");
        if !self.shown.is_empty() {
            sh.put("display_item", nbt(&self.shown));
        }
        keep_uuids(&mut sh, "connected_players", &self.connected);
        c.put("shared_data", Tag::Compound(sh));
        c.put("server_data", Tag::Compound(sv));
    }

    /// `updateConnectedPlayersWithinRange`
    fn connect(&mut self, g: &TenantInner, k: Key, range: f64) {
        let l: Vec<Uuid> = detect(g, k, range, true, false).into_iter().filter(|u| !self.rewarded.contains(u)).collect();
        if l.len() != self.connected.len() || !l.iter().all(|u| self.connected.contains(u)) {
            self.connected = l;
        }
    }
}

/// A `TrialSpawnerConfig` out of our data
fn written_out(v: &Value) -> Compound {
    let mut c = named(v).as_compound().cloned().unwrap_or_default();
    let full = |t: &mut Tag| {
        if let Tag::String(s) = t {
            if !s.contains(':') {
                s.insert_str(0, "minecraft:");
            }
        }
    };
    if let Some(mut t) = c.remove("items_to_drop_when_ominous") {
        full(&mut t);
        c.put("items_to_drop_when_ominous", t);
    }
    if let Some(Tag::List(l)) = c.remove("loot_tables_to_eject") {
        let each = l.into_iter().map(|t| match t {
            Tag::Compound(mut one) => {
                if let Some(mut table) = one.remove("data") {
                    full(&mut table);
                    one.put("data", table);
                }
                Tag::Compound(one)
            }
            t => t,
        });
        c.put("loot_tables_to_eject", Tag::List(each.collect()));
    }
    c
}

/// `SpawnData` out of our data with its ids in full
fn named(v: &Value) -> Tag {
    fn go(v: &Value, id: bool) -> Tag {
        match v {
            Value::Object(o) => {
                let mut c = Compound::new();
                for (k, v) in o {
                    c.put(k.clone(), go(v, matches!(k.as_str(), "id" | "loot_table")));
                }
                Tag::Compound(c)
            }
            Value::Array(l) => Tag::List(l.iter().map(|v| go(v, false)).collect()),
            Value::String(s) if id && !s.contains(':') => Tag::String(format!("minecraft:{s}")),
            Value::String(s) => Tag::String(s.clone()),
            Value::Bool(b) => Tag::Byte(*b as i8),
            Value::Number(n) => n.as_i64().map_or_else(|| Tag::Float(n.as_f64().unwrap_or(0.0) as f32), |i| Tag::Int(i as i32)),
            Value::Null => Tag::Compound(Compound::new()),
        }
    }
    go(v, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_of_the_registry_are_written_with_full_ids() {
        let v = serde_json::json!({"loot_tables_to_eject": [{"weight": 3, "data": "spawners/key"}], "items_to_drop_when_ominous": "a:b", "total_mobs": 2});
        let c = written_out(&v);
        let table = match c.get("loot_tables_to_eject") {
            Some(Tag::List(l)) => l[0].as_compound().and_then(|o| o.get("data")).and_then(Tag::as_str),
            _ => None,
        };
        assert_eq!(table, Some("minecraft:spawners/key"));
        assert_eq!(c.get("items_to_drop_when_ominous").and_then(Tag::as_str), Some("a:b"));
        assert_eq!(c.get("total_mobs").and_then(Tag::as_f64), Some(2.0));
    }
}
