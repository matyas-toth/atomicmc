//! Item vanilla commands: `/give`, `/item replace`, `/enchant` (+ the 1.21.5+ item argument).

use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;

use super::args::{parse_block_pos, Source};
use super::cmd_entity::Want;
use super::commands::syntax_error;
use super::nbt::{Compound, SnbtParser, Tag};
use super::selector::EntityKind;
use crate::inventory::BlockEntityState;
use crate::tenant::{TenantInner, TenantRuntime};

/// Apply a data-component patch compound (`minecraft:<component>` keys) to a stack.
pub fn apply_components(stack: &mut ItemStack, comps: &Compound) -> Result<(), String> {
    for (k, v) in &comps.0 {
        let key = k.strip_prefix("minecraft:").unwrap_or(k);
        match key {
            "custom_name" => stack.set_custom_name(Some(match v {
                Tag::String(s) => s.clone(),
                other => super::nbt::pretty(other),
            })),
            "damage" => stack.damage = v.as_f64().ok_or("damage must be int")? as u16,
            "enchantments" | "stored_enchantments" => {
                let Tag::Compound(m) = v else { return Err("enchantments must be a map".into()) };
                // 1.21.5+: direct map; older `{levels:{..}}` also accepted.
                let m = match m.get("levels") {
                    Some(Tag::Compound(l)) => l.clone(),
                    _ => m.clone(),
                };
                for (en, lv) in &m.0 {
                    let def = atomic_data::enchantment_by_name(en).ok_or_else(|| format!("unknown enchantment {en}"))?;
                    let lvl = lv.as_f64().ok_or("level must be int")? as u8;
                    if key == "enchantments" {
                        stack.set_enchant(def.id, lvl);
                    } else {
                        stack.set_stored_enchant(def.id, lvl);
                    }
                }
            }
            "potion_contents" => {
                let pname = match v {
                    Tag::String(s) => Some(s.clone()),
                    Tag::Compound(c) => c.get("potion").and_then(Tag::as_str).map(str::to_string),
                    _ => None,
                };
                if let Some(p) = pname {
                    let p = p.strip_prefix("minecraft:").unwrap_or(&p).to_string();
                    let pdef = atomic_data::POTIONS.iter().find(|d| d.name == p).ok_or("unknown potion")?;
                    stack.set_potion(Some(pdef.id));
                }
            }
            "unbreakable" => stack.set_unbreakable(true),
            "repair_cost" => stack.set_repair_cost(v.as_f64().ok_or("repair_cost must be int")? as u32),
            "dyed_color" => {
                let rgb = match v {
                    Tag::Compound(c) => c.get("rgb").and_then(Tag::as_f64),
                    t => t.as_f64(),
                };
                stack.set_dyed_color(rgb.map(|x| x as u32));
            }
            "container" => {
                let Tag::List(l) = v else { return Err("container must be a list".into()) };
                let items = l.iter().filter_map(Tag::as_compound).filter_map(|c| {
                    let s = super::cmd_data::item_from_nbt(c.get("item")?.as_compound()?)?;
                    Some((c.get("slot")?.as_f64()? as u8, s.item_id, s.count, s.damage, s.potion_id, s.enchant_bits))
                });
                let items = items.collect();
                stack.modify_extra(|e| e.container_items = items);
            }
            "suspicious_stew_effects" => {
                let Tag::List(l) = v else { return Err("stew effects must be a list".into()) };
                let effects = l.iter().filter_map(Tag::as_compound).filter_map(|c| {
                    let n = c.get("id")?.as_str()?.trim_start_matches("minecraft:").to_string();
                    let id = atomic_data::STATUS_EFFECTS.iter().find(|d| d.name == n)?.id;
                    Some((id, c.get("duration").and_then(Tag::as_f64).unwrap_or(160.0) as i32))
                });
                let effects = effects.collect();
                stack.modify_extra(|e| e.stew_effects = effects);
            }
            // Kept as it is
            _ if atomic_data::DATA_COMPONENTS.contains(&key) => stack.set_component(key, &super::nbt::to_snbt(v)),
            _ => return Err(format!("unsupported component {key}")),
        }
    }
    Ok(())
}

/// Parse a vanilla item argument `[minecraft:]id[comp=snbt,...]` into a count-1 stack.
pub fn parse_item_arg(s: &str) -> Result<ItemStack, Text> {
    let (base, comps) = match s.find('[') {
        Some(i) => (&s[..i], Some(&s[i..])),
        None => (s, None),
    };
    let base = base.strip_prefix("minecraft:").unwrap_or(base);
    let id = atomic_data::item_id_by_name(base)
        .filter(|&i| i != 0)
        .ok_or_else(|| Text::tr("argument.item.id.invalid", vec![Text::lit(base)]))?;
    let mut stack = ItemStack::new(id as i32, 1);
    if let Some(c) = comps {
        // `[k=v,k2=v2]` -> SNBT compound `{k:v,k2:v2}` (keys may contain ':').
        let inner = c.strip_prefix('[').and_then(|x| x.strip_suffix(']')).ok_or_else(|| Text::tr("arguments.item.malformed", vec![]))?;
        let mut comp = Compound::new();
        let bytes = inner.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b',') {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let ks = i;
            while i < bytes.len() && bytes[i] != b'=' {
                i += 1;
            }
            let key = inner[ks..i].trim().to_string();
            i += 1;
            let mut p = SnbtParser::new(&inner[i..]);
            let val = p.parse_value().map_err(|e| Text::tr("arguments.item.component.malformed", vec![Text::lit(key.clone()), Text::lit(e)]))?;
            i += p.pos;
            comp.put(key, val);
        }
        apply_components(&mut stack, &comp)
            .map_err(|e| Text::tr("arguments.item.component.malformed", vec![Text::lit(base), Text::lit(e)]))?;
    }
    Ok(stack)
}

/// `ItemStack.getDisplayName()`: `[<hover name>]`.
pub fn item_display(stack: &ItemStack) -> Text {
    let name = match stack.custom_name() {
        Some(n) => Text::Concat(vec![Text::lit(n)]).flag("italic"),
        None => Text::Concat(vec![Text::tr(super::selector::item_name_key(stack), vec![])]),
    };
    let shown = Text::tr("chat.square_brackets", vec![name]);
    if stack.is_empty() {
        return shown;
    }
    let nbt = super::entity_nbt::item_nbt(stack);
    let components = nbt.get("components").filter(|c| !matches!(c, super::nbt::Tag::Compound(c) if c.is_empty())).map(|c| {
        let mut b = Vec::new();
        c.write_payload(&mut b);
        b
    });
    let id = format!("minecraft:{}", atomic_protocol::items::item_name(stack.item_id));
    shown.color(super::equipment::rarity_color(stack)).hover_item(&id, stack.count as i32, components.as_deref())
}

/// Resolve a vanilla `SlotArgument` for a player to AtomicMC slot storage.
pub enum PlayerSlot {
    Container(usize),
    Ender(usize),
    Cursor,
}

pub fn player_slot(name: &str, held: u8) -> Option<PlayerSlot> {
    let (group, idx) = match name.split_once('.') {
        Some((a, b)) => (a, b),
        None => (name, ""),
    };
    let n = idx.parse::<usize>().ok();
    Some(match (group, idx) {
        ("container", _) => {
            let n = n?;
            match n {
                0..=8 => PlayerSlot::Container(36 + n),
                9..=35 => PlayerSlot::Container(n),
                _ => return None,
            }
        }
        ("hotbar", _) if n? <= 8 => PlayerSlot::Container(36 + n?),
        ("inventory", _) if n? <= 26 => PlayerSlot::Container(9 + n?),
        ("enderchest", _) if n? <= 26 => PlayerSlot::Ender(n?),
        ("armor", "head") => PlayerSlot::Container(5),
        ("armor", "chest") => PlayerSlot::Container(6),
        ("armor", "legs") => PlayerSlot::Container(7),
        ("armor", "feet") => PlayerSlot::Container(8),
        ("weapon", "") | ("weapon", "mainhand") => PlayerSlot::Container(36 + held as usize % 9),
        ("weapon", "offhand") => PlayerSlot::Container(45),
        ("player", "cursor") => PlayerSlot::Cursor,
        ("player", rest) if rest.starts_with("crafting.") => {
            let k: usize = rest["crafting.".len()..].parse().ok()?;
            if k > 3 {
                return None;
            }
            PlayerSlot::Container(1 + k)
        }
        _ => return None,
    })
}

impl TenantRuntime {
    pub fn vanilla_item_command(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        line: &str,
        root: &str,
        a: &[&str],
        interner: &atomic_world::section::SectionInterner,
    ) -> bool {
        let src = self.player_source(g, src_eid);
        match root {
            "give" => self.cmd_give(g, src_eid, &src, line, a),
            "item" => self.cmd_item(g, src_eid, &src, line, a, interner),
            "enchant" => self.cmd_enchant(g, src_eid, &src, line, a),
            _ => return false,
        }
        true
    }

    fn cmd_give(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let [tok, item_s, rest @ ..] = a else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        };
        let Some(targets) = self.resolve_targets(g, src_eid, src, tok, Want::Players, line) else { return };
        let proto = match parse_item_arg(item_s) {
            Ok(s) => s,
            Err(e) => {
                self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                return;
            }
        };
        let count: i32 = match rest.first() {
            None => 1,
            Some(c) => match c.parse::<i32>() {
                Ok(v) if v >= 1 => v,
                _ => {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.integer.low", vec![Text::lit("1"), Text::lit(*c)]), line, line.len()));
                    return;
                }
            },
        };
        let max_stack = proto.max_stack_size().max(1) as i32;
        if count > max_stack * 100 {
            self.cmd_failure(
                g,
                src_eid,
                Text::tr("commands.give.failed.toomanyitems", vec![Text::lit((max_stack * 100).to_string()), item_display(&proto)]),
            );
            return;
        }
        for t in &targets {
            let mut left = count;
            let mut drops: Vec<ItemStack> = Vec::new();
            if let Some(p) = g.players.get_mut(&t.eid) {
                while left > 0 {
                    let n = left.min(max_stack);
                    left -= n;
                    let mut st = proto;
                    st.count = n as u8;
                    let rem = p.inventory.add_stack(st);
                    if rem > 0 {
                        st.count = rem;
                        drops.push(st);
                    }
                }
            }
            for d in drops {
                let (dim, x, y, z) = (t.dim, t.pos.0, t.pos.1, t.pos.2);
                self.spawn_dropped_item_locked(g, dim, d, x, y, z);
            }
        }
        g.survival_dirty = true;
        let msg = if targets.len() == 1 {
            Text::tr(
                "commands.give.success.single",
                vec![Text::lit(count.to_string()), item_display(&proto), targets[0].display_name()],
            )
        } else {
            Text::tr(
                "commands.give.success.multiple",
                vec![Text::lit(count.to_string()), item_display(&proto), Text::lit(targets.len().to_string())],
            )
        };
        self.cmd_success(g, src_eid, msg, true);
    }

    fn cmd_item(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str], interner: &atomic_world::section::SectionInterner) {
        let bad = |rt: &Self, g: &mut TenantInner| {
            rt.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()))
        };
        let (target_kind, rest) = match a {
            ["replace", "entity", tok, rest @ ..] => (Ok(*tok), rest),
            ["replace", "block", x, y, z, rest @ ..] => (Err((*x, *y, *z)), rest),
            _ => {
                bad(self, g);
                return;
            }
        };
        let [slot_s, "with", item_s, cnt @ ..] = rest else {
            bad(self, g);
            return;
        };
        let mut stack = match parse_item_arg(item_s) {
            Ok(s) => s,
            Err(e) => {
                self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                return;
            }
        };
        let count = match cnt.first() {
            None => 1,
            Some(c) => match c.parse::<i32>() {
                Ok(v) if (1..=99).contains(&v) => v,
                _ => {
                    bad(self, g);
                    return;
                }
            },
        };
        stack.count = count.min(stack.max_stack_size().max(1) as i32) as u8;
        match target_kind {
            Ok(tok) => {
                let Some(targets) = self.resolve_targets(g, src_eid, src, tok, Want::Entities, line) else { return };
                let mut changed = Vec::new();
                for t in &targets {
                    if t.kind != EntityKind::Player {
                        continue;
                    }
                    let Some(p) = g.players.get_mut(&t.eid) else { continue };
                    match player_slot(slot_s, p.held_slot) {
                        Some(PlayerSlot::Container(i)) => p.inventory.slots[i] = stack,
                        Some(PlayerSlot::Ender(i)) => p.inventory.ender_chest[i] = stack,
                        Some(PlayerSlot::Cursor) => p.inventory.cursor = stack,
                        None => continue,
                    }
                    changed.push(t.clone());
                }
                if changed.is_empty() {
                    self.cmd_failure(g, src_eid, Text::tr("commands.item.target.no_changes", vec![Text::lit(*slot_s)]));
                    return;
                }
                g.survival_dirty = true;
                let msg = if changed.len() == 1 {
                    Text::tr("commands.item.entity.set.success.single", vec![changed[0].display_name(), item_display(&stack)])
                } else {
                    Text::tr(
                        "commands.item.entity.set.success.multiple",
                        vec![Text::lit(changed.len().to_string()), item_display(&stack)],
                    )
                };
                self.cmd_success(g, src_eid, msg, true);
            }
            Err((x, y, z)) => {
                let Some((bx, by, bz)) = parse_block_pos(&[x, y, z], src) else {
                    bad(self, g);
                    return;
                };
                let pos = BlockPos::new(bx, by, bz);
                let dim = src.dim;
                if !g.block_entities.contains_key(&(dim, pos)) {
                    let st = g.world_for_mut(dim).get_block(pos);
                    if let Some(be) = super::cmd_world::default_block_entity(st) {
                        g.block_entities.insert((dim, pos), be);
                    }
                }
                let idx = slot_s.strip_prefix("container.").and_then(|n| n.parse::<usize>().ok());
                let Some(be) = g.block_entities.get_mut(&(dim, pos)) else {
                    self.cmd_failure(
                        g,
                        src_eid,
                        Text::tr("commands.item.target.not_a_container", vec![Text::lit(bx.to_string()), Text::lit(by.to_string()), Text::lit(bz.to_string())]),
                    );
                    return;
                };
                let slot_ref: Option<&mut ItemStack> = match (be, idx) {
                    (BlockEntityState::Chest(c) | BlockEntityState::ShulkerBox(c), Some(i)) => c.slots.get_mut(i),
                    (BlockEntityState::Hopper(h), Some(i)) => h.slots.get_mut(i),
                    (BlockEntityState::Dispenser(d), Some(i)) => d.slots.get_mut(i),
                    (BlockEntityState::BrewingStand(b), Some(i)) => b.slots.get_mut(i),
                    (BlockEntityState::Furnace(f), Some(0)) => Some(&mut f.input),
                    (BlockEntityState::Furnace(f), Some(1)) => Some(&mut f.fuel),
                    (BlockEntityState::Furnace(f), Some(2)) => Some(&mut f.output),
                    _ => None,
                };
                let Some(slot) = slot_ref else {
                    self.cmd_failure(g, src_eid, Text::tr("commands.item.target.no_such_slot", vec![Text::lit(*slot_s)]));
                    return;
                };
                *slot = stack;
                g.survival_dirty = true;
                self.block_entity_changed_locked(g, dim, pos, interner);
                self.cmd_success(
                    g,
                    src_eid,
                    Text::tr(
                        "commands.item.block.set.success",
                        vec![Text::lit(bx.to_string()), Text::lit(by.to_string()), Text::lit(bz.to_string()), item_display(&stack)],
                    ),
                    true,
                );
            }
        }
    }

    fn cmd_enchant(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let [tok, ench, rest @ ..] = a else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        };
        let Some(targets) = self.resolve_targets(g, src_eid, src, tok, Want::Entities, line) else { return };
        let en = ench.strip_prefix("minecraft:").unwrap_or(ench);
        let Some(def) = atomic_data::enchantment_by_name(en) else {
            self.cmd_failure(g, src_eid, Text::tr("argument.resource.not_found", vec![Text::lit(en), Text::lit("minecraft:enchantment")]));
            return;
        };
        let level: i32 = match rest.first() {
            None => 1,
            Some(s) => match s.parse::<i32>() {
                Ok(v) if v >= 0 => v,
                _ => {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("parsing.int.invalid", vec![Text::lit(*s)]), line, line.len()));
                    return;
                }
            },
        };
        if level > def.max_level as i32 {
            self.cmd_failure(
                g,
                src_eid,
                Text::tr("commands.enchant.failed.level", vec![Text::lit(level.to_string()), Text::lit(def.max_level.to_string())]),
            );
            return;
        }
        let mut ok = 0usize;
        let single = targets.len() == 1;
        for t in &targets {
            let Some(p) = g.players.get_mut(&t.eid) else {
                if single {
                    self.cmd_failure(g, src_eid, Text::tr("commands.enchant.failed.entity", vec![t.display_name()]));
                    return;
                }
                continue;
            };
            let slot_idx = 36 + (p.held_slot as usize % 9);
            let item = p.inventory.slots[slot_idx];
            if item.is_empty() {
                if single {
                    let name = Text::lit(p.username.clone());
                    self.cmd_failure(g, src_eid, Text::tr("commands.enchant.failed.itemless", vec![name]));
                    return;
                }
                continue;
            }
            let supported = def.supported_items_tag == u16::MAX
                || atomic_data::item_has_tag(def.supported_items_tag, item.item_id as u16);
            if !supported {
                if single {
                    self.cmd_failure(
                        g,
                        src_eid,
                        Text::tr("commands.enchant.failed.incompatible", vec![Text::tr(super::selector::item_name_key(&item), vec![])]),
                    );
                    return;
                }
                continue;
            }
            p.inventory.slots[slot_idx].set_enchant(def.id, level as u8);
            ok += 1;
        }
        if ok == 0 {
            self.cmd_failure(g, src_eid, Text::tr("commands.enchant.failed", vec![]));
            return;
        }
        g.survival_dirty = true;
        let full = Text::Concat(vec![
            Text::tr(format!("enchantment.minecraft.{}", def.name), vec![]),
            Text::lit(" "),
            Text::tr(format!("enchantment.level.{level}"), vec![]),
        ]);
        let msg = if single {
            Text::tr("commands.enchant.success.single", vec![full, targets[0].display_name()])
        } else {
            Text::tr("commands.enchant.success.multiple", vec![full, Text::lit(ok.to_string())])
        };
        self.cmd_success(g, src_eid, msg, true);
    }
}
