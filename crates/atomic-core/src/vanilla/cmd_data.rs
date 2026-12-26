//! `/data get` and `/summon` (vanilla `DataCommands` / `SummonCommand`).

use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_world::section::SectionInterner;
use uuid::Uuid;

use super::args::{parse_vec3, Source};
use super::commands::syntax_error;
use super::nbt::{parse_snbt_compound, Compound, Tag};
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
            "data" => {
                let _ = line;
                if let Err(e) = self.cmd_data(g, src_eid, &src, a) {
                    self.cmd_failure(g, src_eid, e);
                }
            }
            "summon" => self.cmd_summon(g, src_eid, &src, line, a, interner),
            _ => return false,
        }
        true
    }

    fn cmd_summon(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str], _interner: &SectionInterner) {
        let Some(type_tok) = a.first() else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        };
        let tname = type_tok.strip_prefix("minecraft:").unwrap_or(type_tok).to_string();
        if matches!(tname.as_str(), "player" | "fishing_bobber") {
            self.cmd_failure(g, src_eid, Text::tr("entity.not_summonable", vec![Text::lit(format!("minecraft:{tname}"))]));
            return;
        }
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
        // tryAddFreshEntityWithPassengers
        let mut wanted = Vec::new();
        uuids(&nbt, &mut wanted);
        if !wanted.is_empty() && g.entity_views().iter().any(|e| wanted.contains(&e.uuid)) {
            self.cmd_failure(g, src_eid, Text::tr("commands.summon.failed.uuid", vec![]));
            return;
        }
        // Any NBT, even none in it, leaves the entity as it is.
        let made = if a.len() > 4 && nbt.is_empty() {
            self.load_entity(g, &tname, Uuid::new_v4(), src.dim, [pos.0, pos.1, pos.2], &nbt).map(|id| self.name_of(g, id))
        } else {
            self.summon_entity(g, src.dim, &tname, pos, &nbt)
        };
        match made {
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
        let id = super::entity_state::uuid_from(nbt.get("UUID")).unwrap_or_else(Uuid::new_v4);
        let eid = self.load_entity(g, tname, id, dim, [pos.0, pos.1, pos.2], nbt)?;
        // SummonCommand: finalizeSpawn unless there is any NBT
        if nbt.is_empty() {
            use crate::mob::birth::{be_born, Group, Reason};
            let b = g.birth_at(dim, [pos.0, pos.1, pos.2], Reason::Command);
            let mut jockey = None;
            if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == eid && m.def().name != "armor_stand") {
                let mut r = crate::mob::Rng(m.uuid.as_u128() as u64);
                jockey = be_born(m, &b, &mut Group::default(), &mut r);
                if let Some(v) = super::villager::villager_mut(m).filter(|_| tname == "villager") {
                    v.kind = crate::mob::villagers::kind_of_biome(b.biome);
                }
            }
            if let Some(j) = jockey {
                self.bring(g, eid, j, &b);
            }
        }
        Some(self.name_of(g, eid))
    }
}

/// Every UUID something to be summoned wants to have.
fn uuids(c: &Compound, out: &mut Vec<Uuid>) {
    out.extend(super::entity_state::uuid_from(c.get("UUID")));
    if let Some(Tag::List(l)) = c.get("Passengers") {
        l.iter().filter_map(Tag::as_compound).for_each(|p| uuids(p, out));
    }
}
