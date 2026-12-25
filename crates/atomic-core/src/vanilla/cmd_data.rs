//! `/data get` and `/summon` (vanilla `DataCommands` / `SummonCommand`).

use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::{ITEM_ENTITY_TYPE_ID, PRIMED_TNT_ENTITY_TYPE_ID};
use atomic_world::section::SectionInterner;
use uuid::Uuid;

use super::args::{parse_block_pos, parse_vec3, Source};
use super::cmd_entity::Want;
use super::commands::syntax_error;
use super::entity_nbt::entity_nbt;
use super::nbt::{parse_path, parse_snbt_compound, path_get, pretty, Compound, Tag};
use crate::mob_ai::{DroppedItemEntity, MobExtra, PrimedTntEntity, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};

/// Parse an item stack compound (`{id: "...", count: N}`) into an [`ItemStack`].
pub fn item_from_nbt(c: &Compound) -> Option<ItemStack> {
    let id = c.get("id")?.as_str()?;
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    let item_id = atomic_data::item_id_by_name(id)? as i32;
    let count = c.get("count").and_then(Tag::as_f64).unwrap_or(1.0) as i32;
    let mut s = ItemStack::new(item_id, count.clamp(1, 99) as u8);
    if let Some(Tag::Compound(comps)) = c.get("components") {
        if let Some(d) = comps.get("minecraft:damage").and_then(Tag::as_f64) {
            s.damage = d as u16;
        }
        if let Some(Tag::Compound(e)) = comps.get("minecraft:enchantments") {
            for (k, v) in &e.0 {
                if let (Some(def), Some(lvl)) = (atomic_data::enchantment_by_name(k), v.as_f64()) {
                    s.set_enchant(def.id, lvl as u8);
                }
            }
        }
        if let Some(n) = comps.get("minecraft:custom_name").and_then(Tag::as_str) {
            s.set_custom_name(Some(n.to_string()));
        }
    }
    Some(s)
}

/// Load vanilla mob NBT keys AtomicMC simulates into a mob (`readAdditionalSaveData` subset).
pub fn apply_mob_nbt(mob: &mut WorldMob, nbt: &Compound) {
    if let Some(Tag::List(r)) = nbt.get("Rotation") {
        if let Some(y) = r.first().and_then(Tag::as_f64) {
            mob.yaw = y as f32;
        }
    }
    if let Some(Tag::List(l)) = nbt.get("Motion") {
        if l.len() == 3 {
            mob.vx = l[0].as_f64().unwrap_or(0.0);
            mob.vy = l[1].as_f64().unwrap_or(0.0);
            mob.vz = l[2].as_f64().unwrap_or(0.0);
        }
    }
    // Slime / Magma Cube `Size` (stored size - 1): setSize() rescales max health = size^2.
    if let Some(sz) = nbt.get("Size").and_then(Tag::as_f64) {
        if let MobExtra::Slime { size } = &mut mob.extra {
            let s = (sz as i32 + 1).clamp(1, 127) as u8;
            *size = s;
            let mh = (s as f64) * (s as f64);
            let ext = mob.ext_mut();
            super::attributes::get_mut(&mut ext.attributes, super::attributes::attr::MAX_HEALTH).base = Some(mh);
            mob.health = mh as f32;
        }
    }
    if let Some(h) = nbt.get("Health").and_then(Tag::as_f64) {
        mob.health = h as f32;
    }
    let num = |k: &str| nbt.get(k).and_then(Tag::as_f64);
    let on = |k: &str| num(k).is_some_and(|v| v != 0.0);
    if let Some(age) = num("Age") {
        mob.age = age as i32;
        mob.is_baby = age < 0.0;
    }
    mob.is_baby |= on("IsBaby");
    if let Some(v) = num("InLove") {
        mob.love_ticks = v.clamp(0.0, 65535.0) as u16;
    }
    if let (Some(sh), MobExtra::Sheep { sheared }) = (num("Sheared"), &mut mob.extra) {
        *sheared = sh != 0.0;
    }
    if let Some(v) = num("Color") {
        mob.color = v as u8 & 15;
    }
    if let Some(v) = num("Fire") {
        mob.fire_ticks = v.clamp(0.0, 32767.0) as u16;
    }
    if let Some(v) = num("AngerTime") {
        mob.anger_ticks = v.clamp(0.0, 32767.0) as u16;
    }
    if let Some(v) = num("EggLayTime") {
        mob.egg_time = v as i32;
    }
    if let Some(v) = nbt.get("variant").or_else(|| nbt.get("Type")).and_then(Tag::as_str) {
        let v = v.trim_start_matches("minecraft:");
        let i = crate::mob_ai::variants(mob.def().name).iter().position(|x| *x == v);
        mob.variant = i.unwrap_or(mob.variant as usize) as u8;
    }
    mob.sitting |= on("Sitting");
    mob.charged |= on("powered");
    mob.player_created |= on("PlayerCreated");
    if let Some(s) = nbt.get("carriedBlockState").and_then(Tag::as_compound).and_then(super::entity_nbt::block_state_from_nbt) {
        mob.carried = s;
    }
    if let Some(Tag::IntArray(a)) = nbt.get("Owner") {
        if a.len() == 4 {
            let u = a.iter().fold(0u128, |u, v| u << 32 | *v as u32 as u128);
            mob.owner_uuid = Some(Uuid::from_u128(u));
            mob.extra = MobExtra::Tamed { owner_eid: -1 };
        }
    }
    if let Some(Tag::Compound(e)) = nbt.get("equipment") {
        let mut items = [ItemStack::EMPTY; 6];
        for (k, slot) in ["mainhand", "offhand", "feet", "legs", "chest", "head"].iter().enumerate() {
            if let Some(s) = e.get(slot).and_then(Tag::as_compound).and_then(item_from_nbt) {
                items[k] = s;
            }
        }
        mob.equipment = items.iter().any(|i| !i.is_empty()).then(|| Box::new(items));
        if e.get("saddle").is_some() {
            mob.extra = MobExtra::Saddled { owner_eid: None, rider_eid: None };
        }
    }
    if let Some(Tag::List(l)) = nbt.get("attributes") {
        use super::attributes as at;
        for a in l.iter().filter_map(Tag::as_compound) {
            let Some(id) = a.get("id").and_then(Tag::as_str).and_then(at::attr_id) else { continue };
            let o = at::get_mut(&mut mob.ext_mut().attributes, id);
            o.base = a.get("base").and_then(Tag::as_f64).or(o.base);
            if let Some(Tag::List(ms)) = a.get("modifiers") {
                o.modifiers = ms
                    .iter()
                    .filter_map(Tag::as_compound)
                    .filter_map(|m| {
                        Some(at::Modifier {
                            id: m.get("id")?.as_str()?.to_string(),
                            amount: m.get("amount")?.as_f64()?,
                            op: at::Op::parse(m.get("operation")?.as_str()?)?,
                        })
                    })
                    .collect();
            }
        }
    }
    if let Some(Tag::List(l)) = nbt.get("active_effects") {
        for e in l.iter().filter_map(Tag::as_compound) {
            let Some(name) = e.get("id").and_then(Tag::as_str) else { continue };
            let name = name.strip_prefix("minecraft:").unwrap_or(name);
            let Some(def) = atomic_data::STATUS_EFFECTS.iter().find(|d| d.name == name) else { continue };
            let n = |k: &str, d: f64| e.get(k).and_then(Tag::as_f64).unwrap_or(d);
            mob.ext_mut().effects.add(def.id, n("amplifier", 0.0) as u8, n("duration", 0.0) as i32);
        }
    }
    let flag = |k: &str| nbt.get(k).and_then(Tag::as_f64).map(|v| v != 0.0);
    let keys = ["NoAI", "PersistenceRequired", "Silent", "NoGravity", "Glowing", "Invulnerable", "CustomNameVisible"];
    if keys.iter().any(|k| nbt.get(k).is_some()) || nbt.get("CustomName").is_some() || nbt.get("Tags").is_some() {
        let ext = mob.ext_mut();
        if let Some(v) = flag("NoAI") {
            ext.no_ai = v;
        }
        if let Some(v) = flag("PersistenceRequired") {
            ext.persistence_required = v;
        }
        if let Some(v) = flag("Silent") {
            ext.silent = v;
        }
        if let Some(v) = flag("NoGravity") {
            ext.no_gravity = v;
        }
        if let Some(v) = flag("Glowing") {
            ext.glowing = v;
        }
        if let Some(v) = flag("Invulnerable") {
            ext.invulnerable = v;
        }
        if let Some(v) = flag("CustomNameVisible") {
            ext.custom_name_visible = v;
        }
        if let Some(n) = nbt.get("CustomName") {
            ext.custom_name = n.as_str().map(str::to_string);
        }
        if let Some(Tag::List(tags)) = nbt.get("Tags") {
            ext.tags = tags.iter().filter_map(|t| t.as_str().map(str::to_string)).collect();
        }
    }
}

impl TenantRuntime {
    pub fn vanilla_data_command(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        line: &str,
        root: &str,
        a: &[&str],
        interner: &SectionInterner,
    ) -> bool {
        let src = self.player_source(g, src_eid);
        match root {
            "data" => self.cmd_data(g, src_eid, &src, line, a),
            "summon" => self.cmd_summon(g, src_eid, &src, line, a, interner),
            _ => return false,
        }
        true
    }

    fn cmd_data(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let unknown = |rt: &Self, g: &mut TenantInner| {
            rt.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()))
        };
        let Some((&op, rest)) = a.split_first() else {
            unknown(self, g);
            return;
        };
        enum Acc {
            Entity(super::selector::EntityView),
            Block(atomic_protocol::types::BlockPos),
        }
        let (acc, root, header, tail): (Acc, Tag, Vec<Text>, &[&str]) = match rest {
            ["entity", tok, tail @ ..] => {
                let Some(t) = self.resolve_targets(g, src_eid, src, tok, Want::SingleEntity, line) else {
                    return;
                };
                let e = t[0].clone();
                let root = Tag::Compound(entity_nbt(g, &e));
                let h = vec![e.display_name()];
                (Acc::Entity(e), root, h, tail)
            }
            ["block", x, y, z, tail @ ..] => {
                let Some((bx, by, bz)) = parse_block_pos(&[x, y, z], src) else {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.pos3d.incomplete", vec![]), line, line.len()));
                    return;
                };
                let pos = atomic_protocol::types::BlockPos::new(bx, by, bz);
                let Some(nbt) = super::entity_nbt::be_nbt(g, src.dim, pos) else {
                    self.cmd_failure(g, src_eid, Text::tr("commands.data.block.invalid", vec![]));
                    return;
                };
                (
                    Acc::Block(pos),
                    Tag::Compound(nbt),
                    vec![Text::lit(bx.to_string()), Text::lit(by.to_string()), Text::lit(bz.to_string())],
                    tail,
                )
            }
            _ => {
                unknown(self, g);
                return;
            }
        };
        let is_block = matches!(acc, Acc::Block(_));
        if op == "get" {
            let key = if is_block { "commands.data.block.query" } else { "commands.data.entity.query" };
            match tail {
                [] => {
                    let mut args = header;
                    args.push(Text::lit(pretty(&root)));
                    self.cmd_success(g, src_eid, Text::tr(key, args), false);
                }
                [path_s, scale @ ..] => {
                    let Ok(path) = parse_path(path_s) else {
                        self.cmd_failure(g, src_eid, syntax_error(Text::tr("arguments.nbtpath.node.invalid", vec![]), line, line.len()));
                        return;
                    };
                    let found = path_get(&root, &path);
                    if found.is_empty() {
                        self.cmd_failure(g, src_eid, Text::tr("arguments.nbtpath.nothing_found", vec![Text::lit(*path_s)]));
                        return;
                    }
                    if found.len() > 1 {
                        self.cmd_failure(g, src_eid, Text::tr("commands.data.get.multiple", vec![]));
                        return;
                    }
                    let tag = found[0].clone();
                    match scale.first() {
                        None => {
                            let mut args = header;
                            args.push(Text::lit(pretty(&tag)));
                            self.cmd_success(g, src_eid, Text::tr(key, args), false);
                        }
                        Some(sc) => {
                            let Ok(scale_v) = sc.parse::<f64>() else {
                                unknown(self, g);
                                return;
                            };
                            let Some(v) = tag.as_f64() else {
                                self.cmd_failure(g, src_eid, Text::tr("commands.data.get.invalid", vec![Text::lit(*path_s)]));
                                return;
                            };
                            let r = (v * scale_v).floor() as i32;
                            let gkey = if is_block { "commands.data.block.get" } else { "commands.data.entity.get" };
                            let mut args = vec![Text::lit(*path_s)];
                            args.extend(header);
                            args.push(Text::lit(format!("{scale_v:.2}")));
                            args.push(Text::lit(r.to_string()));
                            self.cmd_success(g, src_eid, Text::tr(gkey, args), false);
                        }
                    }
                }
            }
            return;
        }
        if let Acc::Entity(e) = &acc {
            if e.kind == super::selector::EntityKind::Player {
                self.cmd_failure(g, src_eid, Text::tr("commands.data.entity.invalid", vec![]));
                return;
            }
        }
        let mut new_root = root.clone();
        match (op, tail) {
            ("merge", [snbt]) => {
                let Ok(c) = parse_snbt_compound(snbt) else {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.nbt.expected.compound", vec![]), line, line.len()));
                    return;
                };
                if let Tag::Compound(rc) = &mut new_root {
                    super::nbt::merge_into(rc, &c);
                }
            }
            ("modify", [path_s, mode, "value", snbt]) => {
                let (Ok(path), Ok(v)) = (parse_path(path_s), super::nbt::parse_snbt(snbt)) else {
                    unknown(self, g);
                    return;
                };
                let changed = match *mode {
                    "set" => super::nbt::path_set(&mut new_root, &path, &v),
                    "merge" => {
                        let Tag::Compound(vc) = &v else {
                            self.cmd_failure(g, src_eid, Text::tr("commands.data.modify.expected_object", vec![Text::lit(*snbt)]));
                            return;
                        };
                        let mut cur = path_get(&new_root, &path)
                            .first()
                            .map(|t| (*t).clone())
                            .unwrap_or(Tag::Compound(Compound::new()));
                        if let Tag::Compound(cc) = &mut cur {
                            super::nbt::merge_into(cc, vc);
                        }
                        super::nbt::path_set(&mut new_root, &path, &cur)
                    }
                    _ => {
                        unknown(self, g);
                        return;
                    }
                };
                if changed == 0 {
                    self.cmd_failure(g, src_eid, Text::tr("commands.data.modify.failed", vec![]));
                    return;
                }
            }
            ("remove", [path_s]) => {
                let Ok(path) = parse_path(path_s) else {
                    unknown(self, g);
                    return;
                };
                if super::nbt::path_remove(&mut new_root, &path) == 0 {
                    self.cmd_failure(g, src_eid, Text::tr("arguments.nbtpath.nothing_found", vec![Text::lit(*path_s)]));
                    return;
                }
            }
            _ => {
                unknown(self, g);
                return;
            }
        }
        if new_root == root {
            self.cmd_failure(g, src_eid, Text::tr("commands.data.merge.failed", vec![]));
            return;
        }
        let Tag::Compound(nc) = new_root else { return };
        match acc {
            Acc::Entity(e) => {
                if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == e.eid) {
                    apply_mob_nbt(m, &nc);
                } else if let Some(it) = g.dropped_items.iter_mut().find(|i| i.entity_id == e.eid) {
                    if let Some(st) = nc.get("Item").and_then(Tag::as_compound).and_then(item_from_nbt) {
                        it.item = st;
                    }
                    if let Some(pd) = nc.get("PickupDelay").and_then(Tag::as_f64) {
                        it.pickup_delay = pd as u16;
                    }
                }
            }
            Acc::Block(pos) => {
                // Only keys the block entity stores survive the reload (vanilla drops unknown
                // keys). Containers and beacons are `Nameable` and lockable.
                let mut extra = g.block_entity_extra.remove(&(src.dim, pos)).unwrap_or_default();
                let state = g.world_for_mut(src.dim).get_block(pos);
                for key in super::be_nbt::kept_keys(state) {
                    match nc.get(key) {
                        Some(v) => {
                            extra.put(key, v.clone());
                        }
                        None => {
                            extra.remove(key);
                        }
                    }
                }
                if !extra.is_empty() {
                    g.block_entity_extra.insert((src.dim, pos), extra);
                }
                g.survival_dirty = true;
            }
        }
        let msg = if is_block {
            Text::tr("commands.data.block.modified", header)
        } else {
            Text::tr("commands.data.entity.modified", header)
        };
        self.cmd_success(g, src_eid, msg, true);
    }

    fn cmd_summon(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str], _interner: &SectionInterner) {
        let Some(type_tok) = a.first() else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        };
        let tname = type_tok.strip_prefix("minecraft:").unwrap_or(type_tok).to_string();
        if atomic_data::entity_id_by_name(&tname).is_none() {
            self.cmd_failure(
                g,
                src_eid,
                Text::tr("argument.resource.not_found", vec![Text::lit(tname.clone()), Text::lit("minecraft:entity_type")]),
            );
            return;
        }
        let pos = if a.len() >= 4 {
            match parse_vec3(&a[1..4], src, true) {
                Some(p) => p,
                None => {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.pos3d.incomplete", vec![]), line, line.len()));
                    return;
                }
            }
        } else {
            src.pos
        };
        let nbt = match a.get(4) {
            Some(s) => match parse_snbt_compound(s) {
                Ok(c) => c,
                Err(_) => {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.nbt.expected.compound", vec![]), line, line.len()));
                    return;
                }
            },
            None => Compound::new(),
        };
        if pos.0.abs() > 30_000_000.0 || pos.2.abs() > 30_000_000.0 || pos.1 < -20_000_000.0 || pos.1 >= 20_000_000.0 {
            self.cmd_failure(g, src_eid, Text::tr("commands.summon.invalidPosition", vec![]));
            return;
        }
        match self.summon_entity(g, src.dim, &tname, pos, &nbt) {
            Some(name) => self.cmd_success(g, src_eid, Text::tr("commands.summon.success", vec![name]), true),
            None => self.cmd_failure(g, src_eid, Text::tr("commands.summon.failed", vec![])),
        }
    }

    /// Create an entity of `tname` at `pos` from NBT and announce it; returns its display name.
    pub(crate) fn summon_entity(&self, g: &mut TenantInner, dim: atomic_world::Dimension, tname: &str, pos: (f64, f64, f64), nbt: &Compound) -> Option<Text> {
        let etype = atomic_data::entity_id_by_name(tname)?;
        let comp = self.compression;
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        let motion = match nbt.get("Motion") {
            Some(Tag::List(l)) if l.len() == 3 => (
                l[0].as_f64().unwrap_or(0.0),
                l[1].as_f64().unwrap_or(0.0),
                l[2].as_f64().unwrap_or(0.0),
            ),
            _ => (0.0, 0.0, 0.0),
        };
        let rotation = match nbt.get("Rotation") {
            Some(Tag::List(l)) if l.len() == 2 => (l[0].as_f64().unwrap_or(0.0) as f32, l[1].as_f64().unwrap_or(0.0) as f32),
            _ => (0.0, 0.0),
        };
        let display: Text;
        match tname {
            "item" => {
                let stack = nbt.get("Item").and_then(Tag::as_compound).and_then(item_from_nbt).unwrap_or(ItemStack::EMPTY);
                if stack.is_empty() {
                    return None;
                }
                let pickup = nbt.get("PickupDelay").and_then(Tag::as_f64).unwrap_or(0.0) as u16;
                let age = nbt.get("Age").and_then(Tag::as_f64).unwrap_or(0.0) as u16;
                g.broadcast_dim(dim, encode_spawn_entity(eid, uuid, ITEM_ENTITY_TYPE_ID, pos.0, pos.1, pos.2, 0.0, 0.0, comp));
                g.broadcast_dim(dim, encode_item_entity_metadata(eid, stack, comp));
                if motion != (0.0, 0.0, 0.0) {
                    g.broadcast_dim(dim, encode_set_entity_motion(eid, motion.0, motion.1, motion.2, comp));
                }
                display = match stack.custom_name() {
                    Some(n) => Text::lit(n),
                    None => Text::tr(super::selector::item_description_id(stack.item_id), vec![]),
                };
                g.dropped_items.push(DroppedItemEntity {
                    entity_id: eid,
                    uuid,
                    dimension: dim,
                    item: stack,
                    x: pos.0,
                    y: pos.1,
                    z: pos.2,
                    pickup_delay: pickup,
                    age_ticks: age,
                    vx: motion.0,
                    vy: motion.1,
                    vz: motion.2,
                    on_ground: false,
                    tick_count: 0,
                    in_water: false,
                    water_h: 0.0,
                    lava_h: 0.0,
                });
            }
            "tnt" => {
                let fuse = nbt.get("fuse").and_then(Tag::as_f64).unwrap_or(80.0) as u16;
                g.broadcast_dim(dim, encode_spawn_entity(eid, uuid, PRIMED_TNT_ENTITY_TYPE_ID, pos.0, pos.1, pos.2, 0.0, 0.0, comp));
                g.primed_tnts.push(PrimedTntEntity {
                    entity_id: eid,
                    uuid,
                    dimension: dim,
                    x: pos.0,
                    y: pos.1,
                    z: pos.2,
                    fuse_ticks: fuse,
                    vx: motion.0,
                    vy: motion.1,
                    vz: motion.2,
                    on_ground: false,
                });
                if motion != (0.0, 0.0, 0.0) {
                    g.broadcast_dim(dim, encode_set_entity_motion(eid, motion.0, motion.1, motion.2, comp));
                }
                display = Text::tr("entity.minecraft.tnt", vec![]);
            }
            "falling_block" => {
                let sand = atomic_data::block_state::parse_block_state("sand").unwrap_or(0);
                let state = nbt
                    .get("BlockState")
                    .and_then(Tag::as_compound)
                    .and_then(super::entity_nbt::block_state_from_nbt)
                    .filter(|s| !atomic_world::blocks::is_air(*s))
                    .unwrap_or(sand);
                let drop_item = nbt.get("DropItem").and_then(Tag::as_f64).is_none_or(|v| v != 0.0);
                self.spawn_falling_block_locked(g, dim, pos, motion, state, drop_item, Some((eid, uuid)));
                if let Some(f) = g.falling_blocks.last_mut() {
                    f.time = nbt.get("Time").and_then(Tag::as_f64).unwrap_or(0.0) as u32;
                }
                display = Text::tr("entity.minecraft.falling_block", vec![]);
            }
            "experience_orb" => {
                let geti = |k: &str, d: f64| nbt.get(k).and_then(Tag::as_f64).unwrap_or(d);
                let value = geti("Value", 0.0) as i32;
                g.broadcast_dim(dim, encode_spawn_entity(eid, uuid, etype as i32, pos.0, pos.1, pos.2, 0.0, 0.0, comp));
                g.broadcast_dim(dim, encode_xp_orb_metadata(eid, value, comp));
                if motion != (0.0, 0.0, 0.0) {
                    g.broadcast_dim(dim, encode_set_entity_motion(eid, motion.0, motion.1, motion.2, comp));
                }
                g.xp_orbs.push(crate::mob_ai::ExperienceOrbEntity {
                    entity_id: eid,
                    uuid,
                    dimension: dim,
                    x: pos.0,
                    y: pos.1,
                    z: pos.2,
                    vx: motion.0,
                    vy: motion.1,
                    vz: motion.2,
                    value,
                    count: (geti("Count", 1.0) as i32).max(1),
                    age: geti("Age", 0.0) as i16,
                    health: geti("Health", 5.0) as i16,
                    tick_count: 0,
                    on_ground: false,
                    following: None,
                });
                display = Text::tr("entity.minecraft.experience_orb", vec![]);
            }
            n if crate::mob_ai::ProjectileKind::for_summon(n).is_some() => {
                let (kind, damage) = crate::mob_ai::ProjectileKind::for_summon(n).unwrap();
                let damage = nbt.get("damage").and_then(Tag::as_f64).map_or(damage, |d| d as f32);
                g.broadcast_dim(dim, encode_spawn_entity(eid, uuid, etype as i32, pos.0, pos.1, pos.2, 0.0, 0.0, comp));
                if motion != (0.0, 0.0, 0.0) {
                    g.broadcast_dim(dim, encode_set_entity_motion(eid, motion.0, motion.1, motion.2, comp));
                }
                let mut a = crate::mob_ai::ArrowProjectile::new(dim, kind, [pos.0, pos.1, pos.2], [motion.0, motion.1, motion.2], damage);
                a.entity_id = eid;
                a.uuid = uuid;
                a.in_ground = nbt.get("inGround").and_then(Tag::as_f64).is_some_and(|v| v != 0.0);
                a.life = nbt.get("life").and_then(Tag::as_f64).unwrap_or(0.0) as u16;
                a.crit = nbt.get("crit").and_then(Tag::as_f64).is_some_and(|v| v != 0.0);
                a.pickup = nbt.get("pickup").and_then(Tag::as_f64).unwrap_or(0.0) as u8;
                a.item = nbt.get("Item").or_else(|| nbt.get("item")).and_then(Tag::as_compound).and_then(item_from_nbt).unwrap_or(ItemStack::EMPTY);
                g.arrows.push(a);
                display = Text::tr(&format!("entity.minecraft.{n}"), vec![]);
            }
            _ => {
                let def = atomic_data::entity_def(etype);
                let summonable = def.is_some_and(|d| d.flags & atomic_data::entity_flags::SUMMONABLE != 0);
                if !summonable {
                    return None;
                }
                let is_mob = def.is_some_and(|d| d.flags & atomic_data::entity_flags::MOB != 0);
                let is_vehicle = tname.ends_with("_boat")
                    || tname.ends_with("_raft")
                    || matches!(tname, "minecart" | "chest_minecart" | "hopper_minecart");
                if is_vehicle {
                    use crate::mob_ai::{VehicleEntity, VehicleKind};
                    let kind = match tname {
                        "minecart" => VehicleKind::Minecart,
                        "chest_minecart" => VehicleKind::ChestMinecart,
                        "hopper_minecart" => VehicleKind::HopperMinecart,
                        _ => VehicleKind::Boat,
                    };
                    let container = matches!(kind, VehicleKind::ChestMinecart | VehicleKind::HopperMinecart)
                        .then(|| Box::new([ItemStack::EMPTY; 27]));
                    g.broadcast_dim(dim, encode_spawn_entity(eid, uuid, etype as i32, pos.0, pos.1, pos.2, rotation.0, rotation.1, comp));
                    g.vehicles.push(VehicleEntity {
                        entity_id: eid,
                        uuid,
                        entity_type_id: etype,
                        kind,
                        dimension: dim,
                        x: pos.0,
                        y: pos.1,
                        z: pos.2,
                        yaw: rotation.0,
                        pitch: rotation.1,
                        vx: motion.0,
                        vy: motion.1,
                        vz: motion.2,
                        passenger_eid: None,
                        container,
                        phys: Default::default(),
                    });
                    return Some(Text::tr(format!("entity.minecraft.{tname}"), vec![]));
                }
                if !is_mob {
                    // Entities with `clientTrackingRange == 0` (markers) are never sent to clients.
                    let tracked = super::entity_data::VANILLA_ENTITY_TYPES
                        .get(etype as usize)
                        .is_none_or(|t| t.tracking_range > 0);
                    if tracked {
                        g.broadcast_dim(dim, encode_spawn_entity(eid, uuid, etype as i32, pos.0, pos.1, pos.2, rotation.0, rotation.1, comp));
                    }
                    let custom = nbt.get("CustomName").and_then(Tag::as_str).map(str::to_string);
                    g.generic_entities.push(crate::mob_ai::GenericEntity {
                        entity_id: eid,
                        uuid,
                        entity_type_id: etype,
                        dimension: dim,
                        x: pos.0,
                        y: pos.1,
                        z: pos.2,
                        yaw: rotation.0,
                        pitch: rotation.1,
                        nbt: (!nbt.is_empty()).then(|| Box::new(nbt.clone())),
                    });
                    let name = match custom {
                        Some(n) => Text::lit(n),
                        None => Text::tr(format!("entity.minecraft.{tname}"), vec![]),
                    };
                    return Some(name);
                }
                let mut mob = WorldMob::new(eid, uuid, etype, dim, pos.0, pos.1, pos.2);
                mob.vx = motion.0;
                mob.vy = motion.1;
                mob.vz = motion.2;
                apply_mob_nbt(&mut mob, nbt);
                // SummonCommand: finalizeSpawn unless there is any NBT
                if nbt.is_empty() {
                    let mut r = crate::mob::Rng(uuid.as_u128() as u64);
                    crate::mob::spawner::finalize(&mut mob, g.settings.difficulty, None, &mut r);
                }
                display = match mob.custom_name() {
                    Some(n) => Text::lit(n.to_string()),
                    None => Text::tr(format!("entity.minecraft.{tname}"), vec![]),
                };
                self.add_mob(g, mob);
            }
        }
        Some(display)
    }
}
