//! Vanilla attributes (`net.minecraft.world.entity.ai.attributes`): registry defaults/ranges,
//! per-entity base values, modifiers and `AttributeInstance.calculateValue`.
//!
//! Storage is sparse: entities carry only attributes whose base or modifiers differ from the
//! type default, so unmodified entities pay nothing.

/// `(registry path, default, min, max)` in registry (protocol id) order.
pub static ATTRIBUTES: [(&str, f64, f64, f64); 35] = [
    ("armor", 0.0, 0.0, 30.0),
    ("armor_toughness", 0.0, 0.0, 20.0),
    ("attack_damage", 2.0, 0.0, 2048.0),
    ("attack_knockback", 0.0, 0.0, 5.0),
    ("attack_speed", 4.0, 0.0, 1024.0),
    ("block_break_speed", 1.0, 0.0, 1024.0),
    ("block_interaction_range", 4.5, 0.0, 64.0),
    ("burning_time", 1.0, 0.0, 1024.0),
    ("camera_distance", 4.0, 0.0, 32.0),
    ("explosion_knockback_resistance", 0.0, 0.0, 1.0),
    ("entity_interaction_range", 3.0, 0.0, 64.0),
    ("fall_damage_multiplier", 1.0, 0.0, 100.0),
    ("flying_speed", 0.4, 0.0, 1024.0),
    ("follow_range", 32.0, 0.0, 2048.0),
    ("gravity", 0.08, -1.0, 1.0),
    ("jump_strength", 0.42, 0.0, 32.0),
    ("knockback_resistance", 0.0, 0.0, 1.0),
    ("luck", 0.0, -1024.0, 1024.0),
    ("max_absorption", 0.0, 0.0, 2048.0),
    ("max_health", 20.0, 1.0, 1024.0),
    ("mining_efficiency", 0.0, 0.0, 1024.0),
    ("movement_efficiency", 0.0, 0.0, 1.0),
    ("movement_speed", 0.7, 0.0, 1024.0),
    ("oxygen_bonus", 0.0, 0.0, 1024.0),
    ("safe_fall_distance", 3.0, -1024.0, 1024.0),
    ("scale", 1.0, 0.0625, 16.0),
    ("sneaking_speed", 0.3, 0.0, 1.0),
    ("spawn_reinforcements", 0.0, 0.0, 1.0),
    ("step_height", 0.6, 0.0, 10.0),
    ("submerged_mining_speed", 0.2, 0.0, 20.0),
    ("sweeping_damage_ratio", 0.0, 0.0, 1.0),
    ("tempt_range", 10.0, 0.0, 2048.0),
    ("water_movement_efficiency", 0.0, 0.0, 1.0),
    ("waypoint_transmit_range", 0.0, 0.0, 6.0e7),
    ("waypoint_receive_range", 0.0, 0.0, 6.0e7),
];

pub mod attr {
    pub const ARMOR: u8 = 0;
    pub const ARMOR_TOUGHNESS: u8 = 1;
    pub const ATTACK_DAMAGE: u8 = 2;
    pub const ATTACK_KNOCKBACK: u8 = 3;
    pub const ATTACK_SPEED: u8 = 4;
    pub const BLOCK_INTERACTION_RANGE: u8 = 6;
    pub const ENTITY_INTERACTION_RANGE: u8 = 10;
    pub const FALL_DAMAGE_MULTIPLIER: u8 = 11;
    pub const FLYING_SPEED: u8 = 12;
    pub const FOLLOW_RANGE: u8 = 13;
    pub const GRAVITY: u8 = 14;
    pub const JUMP_STRENGTH: u8 = 15;
    pub const KNOCKBACK_RESISTANCE: u8 = 16;
    pub const MAX_HEALTH: u8 = 19;
    pub const MOVEMENT_EFFICIENCY: u8 = 21;
    pub const MOVEMENT_SPEED: u8 = 22;
    pub const SAFE_FALL_DISTANCE: u8 = 24;
    pub const SCALE: u8 = 25;
    pub const SPAWN_REINFORCEMENTS: u8 = 27;
    pub const STEP_HEIGHT: u8 = 28;
    pub const TEMPT_RANGE: u8 = 31;
    pub const WATER_MOVEMENT_EFFICIENCY: u8 = 32;
    pub const WAYPOINT_TRANSMIT_RANGE: u8 = 33;
}

/// `LivingEntity.createLivingAttributes()` set (documentation; data comes from the runtime dump).
#[allow(dead_code)]
const LIVING: &[&str] = &[
    "max_health", "knockback_resistance", "movement_speed", "armor", "armor_toughness", "max_absorption",
    "step_height", "scale", "gravity", "safe_fall_distance", "fall_damage_multiplier", "jump_strength",
    "oxygen_bonus", "burning_time", "explosion_knockback_resistance", "water_movement_efficiency",
    "movement_efficiency", "attack_knockback", "camera_distance", "waypoint_transmit_range",
];
/// `Player.createAttributes()` additions (documentation; data comes from the runtime dump).
#[allow(dead_code)]
const PLAYER: &[&str] = &[
    "attack_damage", "attack_speed", "luck", "block_interaction_range", "entity_interaction_range",
    "block_break_speed", "submerged_mining_speed", "sneaking_speed", "mining_efficiency",
    "sweeping_damage_ratio", "waypoint_receive_range",
];

pub fn attr_id(name: &str) -> Option<u8> {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    ATTRIBUTES.iter().position(|a| a.0 == n).map(|i| i as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Op {
    AddValue,
    AddMultipliedBase,
    AddMultipliedTotal,
}

impl Op {
    pub fn parse(s: &str) -> Option<Op> {
        match s {
            "add_value" => Some(Op::AddValue),
            "add_multiplied_base" => Some(Op::AddMultipliedBase),
            "add_multiplied_total" => Some(Op::AddMultipliedTotal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Modifier {
    pub id: String,
    pub amount: f64,
    pub op: Op,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AttrOverride {
    pub attr: u8,
    pub base: Option<f64>,
    pub modifiers: Vec<Modifier>,
}

/// What an entity is, for default attribute resolution.
#[derive(Debug, Clone, Copy)]
pub enum AttrHolder {
    Player,
    Mob(u16),
}

fn supplier(h: AttrHolder) -> Option<&'static [(u8, f64)]> {
    use super::entity_data::{VANILLA_ENTITY_ATTRS, VANILLA_ENTITY_TYPES};
    let t = match h {
        AttrHolder::Player => VANILLA_ENTITY_TYPES.iter().find(|t| t.name == "player")?,
        AttrHolder::Mob(id) => VANILLA_ENTITY_TYPES.get(id as usize)?,
    };
    if !t.living {
        return None;
    }
    let s = t.attr_start as usize;
    Some(&VANILLA_ENTITY_ATTRS[s..s + t.attr_len as usize])
}

/// Whether the holder has `attr` at all (vanilla `AttributeSupplier.hasAttribute`), from the
/// default attribute suppliers dumped from the Paper runtime.
pub fn has_attribute(h: AttrHolder, attr: u8) -> bool {
    supplier(h).is_some_and(|s| s.iter().any(|&(a, _)| a == attr))
}

/// `Attribute.isClientSyncable`
pub fn syncable(attr: u8) -> bool {
    !matches!(attr, 2 | 3 | 13 | 16 | 27 | 31 | 33 | 34)
}

/// `ClientboundUpdateAttributesPacket`
pub fn encode_attributes(eid: i32, h: AttrHolder, list: &[AttrOverride], comp: Option<usize>) -> bytes::Bytes {
    atomic_protocol::types::build_packet(atomic_protocol::ids::play_cb::UPDATE_ATTRIBUTES, comp, |w| {
        w.write_varint(eid);
        w.write_varint(list.len() as i32);
        for o in list {
            w.write_varint(o.attr as i32);
            w.write_f64(o.base.unwrap_or_else(|| default_base(h, o.attr)));
            w.write_varint(o.modifiers.len() as i32);
            for m in &o.modifiers {
                w.write_str(&m.id);
                w.write_f64(m.amount);
                w.write_varint(m.op as i32);
            }
        }
    })
}

/// Type default base value (`AttributeSupplier.getBaseValue`).
pub fn default_base(h: AttrHolder, attr: u8) -> f64 {
    supplier(h)
        .and_then(|s| s.iter().find(|&&(a, _)| a == attr).map(|&(_, v)| v))
        .unwrap_or(ATTRIBUTES[attr as usize].1)
}

/// `AttributeInstance.calculateValue()` + `Attribute.sanitizeValue()`.
pub fn compute_value(h: AttrHolder, attr: u8, ov: Option<&AttrOverride>) -> f64 {
    let base = ov.and_then(|o| o.base).unwrap_or_else(|| default_base(h, attr));
    let mods: &[Modifier] = ov.map(|o| o.modifiers.as_slice()).unwrap_or(&[]);
    let mut d = base;
    for m in mods.iter().filter(|m| m.op == Op::AddValue) {
        d += m.amount;
    }
    let mut d1 = d;
    for m in mods.iter().filter(|m| m.op == Op::AddMultipliedBase) {
        d1 += d * m.amount;
    }
    for m in mods.iter().filter(|m| m.op == Op::AddMultipliedTotal) {
        d1 *= 1.0 + m.amount;
    }
    let (_, _, min, max) = ATTRIBUTES[attr as usize];
    if d1.is_nan() { min } else { d1.clamp(min, max) }
}

pub fn get<'a>(list: &'a [AttrOverride], attr: u8) -> Option<&'a AttrOverride> {
    list.iter().find(|o| o.attr == attr)
}

pub fn get_mut(list: &mut Vec<AttrOverride>, attr: u8) -> &mut AttrOverride {
    if let Some(i) = list.iter().position(|o| o.attr == attr) {
        return &mut list[i];
    }
    list.push(AttrOverride { attr, base: None, modifiers: Vec::new() });
    list.last_mut().unwrap()
}

/// Attribute templates of mob effects (`MobEffect.addAttributeModifier`), amount per level:
/// `(effect id, attribute id, amount, op, modifier id)`. Float literals keep their `float`
/// widening (`0.2F` -> `0.20000000298023224`) exactly as vanilla stores them.
pub static EFFECT_MODIFIERS: [(u8, u8, f64, Op, &str); 12] = [
    (0, 22, 0.2f32 as f64, Op::AddMultipliedTotal, "minecraft:effect.speed"),
    (1, 22, -0.15f32 as f64, Op::AddMultipliedTotal, "minecraft:effect.slowness"),
    (2, 4, 0.1f32 as f64, Op::AddMultipliedTotal, "minecraft:effect.haste"),
    (3, 4, -0.1f32 as f64, Op::AddMultipliedTotal, "minecraft:effect.mining_fatigue"),
    (4, 2, 3.0, Op::AddValue, "minecraft:effect.strength"),
    (7, 24, 1.0, Op::AddValue, "minecraft:effect.jump_boost"),
    (13, 33, -1.0, Op::AddMultipliedTotal, "minecraft:effect.waypoint_transmit_range_hide"),
    (17, 2, -4.0, Op::AddValue, "minecraft:effect.weakness"),
    (20, 19, 4.0, Op::AddValue, "minecraft:effect.health_boost"),
    (21, 18, 4.0, Op::AddValue, "minecraft:effect.absorption"),
    (25, 17, 1.0, Op::AddValue, "minecraft:effect.luck"),
    (26, 17, -1.0, Op::AddValue, "minecraft:effect.unluck"),
];

/// Stored overrides plus the modifiers contributed by active effects `(effect id, amplifier)`.
pub fn with_effect_modifiers(stored: &[AttrOverride], effects: &[(u8, u8)]) -> Vec<AttrOverride> {
    let mut out = stored.to_vec();
    for &(eid, amp) in effects {
        for &(e, attr, amount, op, id) in EFFECT_MODIFIERS.iter() {
            if e == eid {
                let o = get_mut(&mut out, attr);
                o.modifiers.retain(|m| m.id != id);
                o.modifiers.push(Modifier { id: id.to_string(), amount: amount * (amp as f64 + 1.0), op });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn vanilla_entity_table_matches_registry() {
        use super::super::entity_data::VANILLA_ENTITY_TYPES;
        assert_eq!(VANILLA_ENTITY_TYPES.len(), atomic_data::ENTITY_TYPES.len());
        for (i, t) in VANILLA_ENTITY_TYPES.iter().enumerate() {
            let d = atomic_data::entity_def(i as u16).expect("entity def");
            assert_eq!(d.name, t.name, "entity id {i}");
        }
        assert_eq!(super::default_base(super::AttrHolder::Player, super::attr::MAX_HEALTH), 20.0);
    }

    use super::*;

    #[test]
    fn modifier_math() {
        let ov = AttrOverride {
            attr: attr::MAX_HEALTH,
            base: Some(30.0),
            modifiers: vec![Modifier { id: "parity:bonus".into(), amount: 4.0, op: Op::AddValue }],
        };
        assert_eq!(compute_value(AttrHolder::Player, attr::MAX_HEALTH, Some(&ov)), 34.0);
        assert_eq!(attr_id("minecraft:max_health"), Some(attr::MAX_HEALTH));
        assert_eq!(ATTRIBUTES[attr::MOVEMENT_SPEED as usize].0, "movement_speed");
        assert_eq!(ATTRIBUTES[attr::FOLLOW_RANGE as usize].0, "follow_range");
        for &(_, a, _, _, id) in EFFECT_MODIFIERS.iter() {
            let want = match id {
                "minecraft:effect.speed" | "minecraft:effect.slowness" => "movement_speed",
                "minecraft:effect.haste" | "minecraft:effect.mining_fatigue" => "attack_speed",
                "minecraft:effect.strength" | "minecraft:effect.weakness" => "attack_damage",
                "minecraft:effect.jump_boost" => "safe_fall_distance",
                "minecraft:effect.waypoint_transmit_range_hide" => "waypoint_transmit_range",
                "minecraft:effect.health_boost" => "max_health",
                "minecraft:effect.absorption" => "max_absorption",
                _ => "luck",
            };
            assert_eq!(ATTRIBUTES[a as usize].0, want, "{id}");
        }
    }
}
