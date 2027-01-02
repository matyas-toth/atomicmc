//! Item vanilla commands: `/give`, `/item replace`, `/enchant` (+ the 1.21.5+ item argument).

use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;

use super::args::Source;
use super::cmd_entity::Want;
use super::commands::syntax_error;
use super::nbt::{Compound, SnbtParser, Tag};
use crate::tenant::{TenantInner, TenantRuntime};

/// Apply a data-component patch compound (`minecraft:<component>` keys) to a stack.
pub fn apply_components(stack: &mut ItemStack, comps: &Compound) -> Result<(), String> {
    for (k, v) in &comps.0 {
        if let Some(gone) = k.strip_prefix('!') {
            take_away(stack, gone.trim_start_matches("minecraft:"))?;
            continue;
        }
        let key = k.strip_prefix("minecraft:").unwrap_or(k);
        stack_forget(stack, key);
        match key {
            "custom_name" => stack.set_custom_name(Some(super::server_state::raw_name(v))),
            "damage" => {
                stack.damage = v.as_f64().ok_or("damage must be int")? as u16;
                // Being whole is worth a word for what has no damage by itself.
                if stack.damage == 0 && !super::traits::has_default(stack.item_id, "damage") {
                    stack.set_component("damage", "0");
                }
            }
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
                // Colour, name and effects of its own are kept as they are.
                match v {
                    Tag::Compound(c) if c.0.iter().any(|(k, _)| k != "potion") => {
                        stack.set_component("potion_contents", &super::nbt::to_snbt(&super::components::canonical("potion_contents", v.clone())));
                    }
                    _ => stack.remove_component("potion_contents"),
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
                    Some(atomic_protocol::items::Inside { slot: c.get("slot")?.as_f64()? as u8, item: s })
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
            "charged_projectiles" => {
                let Tag::List(l) = v else { return Err("projectiles must be a list".into()) };
                let items = l.iter().filter_map(Tag::as_compound).filter_map(super::cmd_data::item_from_nbt);
                let items = items.map(|item| atomic_protocol::items::Inside { slot: 0, item }).collect();
                stack.modify_extra(|e| e.charged = items);
            }
            _ if super::traits::is_default(stack.item_id, key, v) => stack.remove_component(key),
            // Kept as it is
            _ if atomic_data::DATA_COMPONENTS.contains(&key) => {
                let v = super::components_in::neat(key, v).unwrap_or_else(|| v.clone());
                stack.set_component(key, &super::nbt::to_snbt(&v));
            }
            _ => return Err(format!("unsupported component {key}")),
        }
    }
    Ok(())
}

/// A component is about to be set: it is not gone any more.
fn stack_forget(stack: &mut ItemStack, key: &str) {
    if stack.extra().is_some_and(|x| x.components.iter().any(|(k, _)| k.strip_prefix('!') == Some(key))) {
        stack.remove_component(&format!("!{key}"));
    }
}

/// `DataComponentPatch` with nothing for a component
fn take_away(stack: &mut ItemStack, key: &str) -> Result<(), String> {
    if !atomic_data::DATA_COMPONENTS.contains(&key) {
        return Err(format!("unknown component {key}"));
    }
    match key {
        "custom_name" => stack.set_custom_name(None),
        "damage" => stack.damage = 0,
        "enchantments" => {
            stack.enchant_bits = if stack.is_overflow() { stack.enchant_bits } else { 0 };
            stack.modify_extra(|e| e.enchantments.clear());
        }
        "stored_enchantments" => stack.modify_extra(|e| e.stored_enchantments.clear()),
        "potion_contents" => stack.set_potion(None),
        "unbreakable" => stack.set_unbreakable(false),
        "repair_cost" => stack.set_repair_cost(0),
        "dyed_color" => stack.set_dyed_color(None),
        "container" => stack.modify_extra(|e| e.container_items.clear()),
        "suspicious_stew_effects" => stack.modify_extra(|e| e.stew_effects.clear()),
        "charged_projectiles" => stack.modify_extra(|e| e.charged.clear()),
        "lore" => stack.modify_extra(|e| e.lore.clear()),
        _ => {}
    }
    stack.remove_component(key);
    if super::traits::has_default(stack.item_id, key) {
        stack.set_component(&format!("!{key}"), "{}");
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
    let id = atomic_data::item_id_by_name(base).ok_or_else(|| Text::tr("argument.item.id.invalid", vec![Text::lit(base)]))?;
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
            if bytes[i] == b'!' {
                while i < bytes.len() && bytes[i] != b',' {
                    i += 1;
                }
                comp.put(inner[ks..i].trim().to_string(), Tag::Compound(Compound::new()));
                continue;
            }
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

/// `Raid.getOminousBannerInstance`
pub fn ominous_banner() -> ItemStack {
    let mut s = ItemStack::new(atomic_data::item_id_by_name("white_banner").unwrap_or(0) as i32, 1);
    let layers = [
        ("rhombus", "cyan"),
        ("stripe_bottom", "light_gray"),
        ("stripe_center", "gray"),
        ("border", "light_gray"),
        ("stripe_middle", "black"),
        ("half_horizontal", "light_gray"),
        ("circle", "light_gray"),
        ("border", "black"),
    ];
    let l: Vec<String> = layers.iter().map(|(p, c)| format!("{{pattern:\"minecraft:{p}\",color:\"{c}\"}}")).collect();
    s.set_component("banner_patterns", &format!("[{}]", l.join(",")));
    s.set_component("tooltip_display", "{hidden_components:[\"minecraft:banner_patterns\"]}");
    s.set_component("item_name", "{translate:\"block.minecraft.ominous_banner\"}");
    s.set_component("rarity", "\"uncommon\"");
    s
}

/// `ItemStack.getDisplayName()`: `[<hover name>]`.
pub fn item_display(stack: &ItemStack) -> Text {
    let name = match stack.custom_name() {
        Some(n) => Text::Concat(vec![super::cmd_more::shown_name(&n)]).flag("italic"),
        None if let Some(t) = super::traits::book_title(stack) => Text::Concat(vec![Text::lit(t)]),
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

impl TenantRuntime {
    pub fn vanilla_item_command(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        line: &str,
        root: &str,
        a: &[&str],
        _interner: &atomic_world::section::SectionInterner,
    ) -> bool {
        let src = self.player_source(g, src_eid);
        match root {
            "give" => self.cmd_give(g, src_eid, &src, line, a),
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
                vec![Text::arg(count), item_display(&proto), targets[0].display_name()],
            )
        } else {
            Text::tr(
                "commands.give.success.multiple",
                vec![Text::arg(count), item_display(&proto), Text::arg(targets.len())],
            )
        };
        g.result = Some(targets.len() as i32);
        self.cmd_success(g, src_eid, msg, true);
    }
}
