//! `/data get` and `/summon` (vanilla `DataCommands` / `SummonCommand`).

use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_world::section::SectionInterner;
use uuid::Uuid;

use super::args::{parse_block_pos, parse_vec3, Source};
use super::cmd_entity::Want;
use super::commands::syntax_error;
use super::nbt::{parse_path, parse_snbt_compound, path_get, pretty, Compound, Tag};
use crate::tenant::{TenantInner, TenantRuntime};

/// Parse an item stack compound (`{id: "...", count: N}`) into an [`ItemStack`].
pub fn item_from_nbt(c: &Compound) -> Option<ItemStack> {
    let id = c.get("id")?.as_str()?;
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    let item_id = atomic_data::item_id_by_name(id)? as i32;
    let count = c.get("count").and_then(Tag::as_f64).unwrap_or(1.0) as i32;
    let mut s = ItemStack::new(item_id, count.clamp(1, 99) as u8);
    if let Some(Tag::Compound(comps)) = c.get("components") {
        // Each on its own: one that cannot be read does not take the others with it.
        for (k, v) in &comps.0 {
            let mut one = Compound::new();
            one.put(k.clone(), v.clone());
            let _ = super::cmd_items::apply_components(&mut s, &one);
        }
    }
    Some(s)
}

/// Slots of a vehicle with a chest or hopper and what its NBT puts there.
pub fn vehicle_items(kind: &str, nbt: &Compound) -> Option<Box<[ItemStack; 27]>> {
    if !matches!(kind, "chest_minecart" | "hopper_minecart") && !kind.ends_with("_chest_boat") && !kind.ends_with("_chest_raft") {
        return None;
    }
    let mut out = Box::new([ItemStack::EMPTY; 27]);
    if let Some(Tag::List(l)) = nbt.get("Items") {
        for c in l.iter().filter_map(Tag::as_compound) {
            let k = c.get("Slot").and_then(Tag::as_f64).unwrap_or(0.0) as usize;
            if let (Some(s), Some(i)) = (out.get_mut(k), item_from_nbt(c)) {
                *s = i;
            }
        }
    }
    Some(out)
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
                let root = Tag::Compound(g.entity_nbt(&e, false));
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
                    super::entity_state::load_mob(m, &nc);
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
                self.set_block_entity(g, src.dim, pos, &nc);
                g.block_changed(src.dim, pos);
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
        let def = atomic_data::entity_def(atomic_data::entity_id_by_name(tname)?)?;
        if def.flags & atomic_data::entity_flags::SUMMONABLE == 0 && !matches!(tname, "item" | "tnt" | "falling_block" | "experience_orb") {
            return None;
        }
        let eid = self.load_entity(g, tname, Uuid::new_v4(), dim, [pos.0, pos.1, pos.2], nbt)?;
        // SummonCommand: finalizeSpawn unless there is any NBT
        if nbt.is_empty() {
            let difficulty = g.settings.difficulty;
            if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == eid && m.def().name != "armor_stand") {
                let mut r = crate::mob::Rng(m.uuid.as_u128() as u64);
                crate::mob::spawner::finalize(m, difficulty, None, &mut r);
            }
        }
        Some(self.name_of(g, eid))
    }
}
