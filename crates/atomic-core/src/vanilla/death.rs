//! `CombatTracker`, death messages and `ServerPlayer.die`.

use super::damage_data::{tag, DAMAGE_SEMANTICS};
use super::living::damage_tags;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::packets::encode_system_chat_text;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::vredstone::tagged;

/// `CombatEntry`
#[derive(Debug, Clone)]
pub struct CombatEntry {
    pub dtype: i32,
    pub attacker: Option<i32>,
    pub damage: f32,
    pub fall: f32,
    /// `FallLocation` id.
    pub place: Option<&'static str>,
    pub tick: u32,
    /// Who the attacker was called when the hit landed, for once they are gone.
    pub(crate) named: Option<Named>,
}

/// `DamageType.msgId`
pub(super) fn message_id(name: &str) -> &str {
    match name {
        "bad_respawn_point" => "badRespawnPoint",
        "campfire" | "in_fire" => "inFire",
        "dragon_breath" => "dragonBreath",
        "dry_out" => "dryout",
        "ender_pearl" => "fall",
        "falling_anvil" => "anvil",
        "falling_block" => "fallingBlock",
        "falling_stalactite" => "fallingStalactite",
        "fly_into_wall" => "flyIntoWall",
        "generic_kill" => "genericKill",
        "hot_floor" => "hotFloor",
        "in_wall" => "inWall",
        "indirect_magic" => "indirectMagic",
        "lightning_bolt" => "lightningBolt",
        "mob_attack" | "mob_attack_no_aggro" | "mob_projectile" | "spit" | "wind_charge" => "mob",
        "on_fire" | "unattributed_fireball" => "onFire",
        "out_of_world" => "outOfWorld",
        "outside_border" => "outsideBorder",
        "player_attack" => "player",
        "player_explosion" => "explosion.player",
        "sweet_berry_bush" => "sweetBerryBush",
        "wither_skull" => "witherSkull",
        n => n,
    }
}

/// `CombatTracker.recordDamage`
pub fn record(p: &mut ConnectedPlayer, e: CombatEntry) {
    // recheckStatus: a pause ends the fight
    let limit = if p.combat.iter().any(|c| c.attacker.is_some()) { 300 } else { 100 };
    if p.combat.last().is_some_and(|l| e.tick.wrapping_sub(l.tick) > limit) {
        p.combat.clear();
    }
    p.combat.push(e);
}

/// `FallLocation.getCurrentFallLocation`
pub fn fall_location(g: &TenantInner, p: &ConnectedPlayer) -> Option<&'static str> {
    let st = g.world_for(p.dimension)?.get_block(BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32));
    let name = atomic_data::block_def_for_state(st).name;
    Some(match name {
        "ladder" => "ladder",
        _ if tagged(st, "climbable") && tagged(st, "trapdoors") => "ladder",
        "vine" => "vines",
        "weeping_vines" | "weeping_vines_plant" => "weeping_vines",
        "twisting_vines" | "twisting_vines_plant" => "twisting_vines",
        "scaffolding" => "scaffolding",
        _ if tagged(st, "climbable") => "other_climbable",
        _ if atomic_data::state_bits::fluid_kind(st) == 1 => "water",
        _ => return None,
    })
}

/// `getMostSignificantFall`
fn significant_fall(l: &[CombatEntry]) -> Option<CombatEntry> {
    let (mut fall, mut fall_at): (Option<CombatEntry>, f32) = (None, 0.0);
    let (mut placed, mut most): (Option<CombatEntry>, f32) = (None, 0.0);
    for (i, e) in l.iter().enumerate() {
        let tags = damage_tags(e.dtype);
        let always = tags & tag::ALWAYS_MOST_SIGNIFICANT_FALL != 0;
        let d = if always { f32::MAX } else { e.fall };
        if (tags & tag::IS_FALL != 0 || always) && d > 0.0 && (fall.is_none() || d > fall_at) {
            fall = Some(if i > 0 { l[i - 1].clone() } else { e.clone() });
            fall_at = d;
        }
        if e.place.is_some() && (placed.is_none() || e.damage > most) {
            placed = Some(e.clone());
            most = e.damage;
        }
    }
    if fall_at > 5.0 {
        fall
    } else if most > 5.0 {
        placed
    } else {
        None
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Named {
    name: Text,
    /// Display name of a renamed weapon.
    weapon: Option<Text>,
}

pub(crate) fn named(g: &TenantInner, eid: i32) -> Option<Named> {
    let name = g.entity_views().into_iter().find(|e| e.eid == eid)?.display_name();
    let held = super::drops::who(g, eid).weapon;
    let weapon = (!held.is_empty() && held.custom_name().is_some()).then(|| super::cmd_items::item_display(&held));
    Some(Named { name, weapon })
}

/// Who gets the blame for a hit, still alive or as they were when it landed.
fn blamed(g: &TenantInner, e: &CombatEntry) -> Option<Named> {
    e.attacker.and_then(|a| named(g, a)).or_else(|| e.named.clone())
}

/// `getDeathMessage` of a tamed animal, for its owner.
pub fn pet_message(g: &TenantInner, m: &crate::mob_ai::WorldMob, attacker: Option<i32>) -> Text {
    let me = named(g, m.entity_id).map_or(Text::lit(""), |n| n.name);
    let kind = m.last_damage.and_then(|d| DAMAGE_SEMANTICS.get(d.0 as usize)).map_or("generic", |d| d.0);
    let key = format!("death.attack.{}", message_id(kind));
    if let Some(who) = attacker.and_then(|a| named(g, a)) {
        return match who.weapon {
            Some(w) => Text::tr(format!("{key}.item"), vec![me, who.name, w]),
            None => Text::tr(key, vec![me, who.name]),
        };
    }
    let now = g.meta.world_age.max(0) as u64;
    let recent = |b: Option<(i32, u64)>| b.filter(|(_, t)| now.saturating_sub(*t) <= 100).and_then(|(a, _)| named(g, a));
    match recent(m.hurt_by_player).or_else(|| recent(m.last_hurt_by)) {
        Some(c) => Text::tr(format!("{key}.player"), vec![me, c.name]),
        None => Text::tr(key, vec![me]),
    }
}

/// `CombatTracker.getDeathMessage`
pub fn death_message(g: &TenantInner, eid: i32) -> Text {
    let me = named(g, eid).map_or(Text::lit(""), |n| n.name);
    let Some(p) = g.players.get(&eid) else { return me };
    let Some(last) = p.combat.last().cloned() else { return Text::tr("death.attack.generic", vec![me]) };
    let kind = DAMAGE_SEMANTICS.get(last.dtype as usize).map_or("generic", |d| d.0);
    let with = |key: &str, who: Named| match who.weapon {
        Some(w) => Text::tr(format!("{key}.item"), vec![me.clone(), who.name, w]),
        None => Text::tr(key, vec![me.clone(), who.name]),
    };
    if matches!(kind, "fall" | "ender_pearl") {
        if let Some(f) = significant_fall(&p.combat) {
            let tags = damage_tags(f.dtype);
            if tags & (tag::IS_FALL | tag::ALWAYS_MOST_SIGNIFICANT_FALL) != 0 {
                return Text::tr(format!("death.fell.accident.{}", f.place.unwrap_or("generic")), vec![me]);
            }
            let finisher = last.attacker;
            let assist = f.attacker.filter(|a| Some(*a) != finisher).and_then(|a| named(g, a).or_else(|| f.named.clone()));
            let killer = finisher.and_then(|a| named(g, a).or_else(|| last.named.clone()));
            return match (assist, killer) {
                (Some(who), _) => with("death.fell.assist", who),
                (None, Some(who)) => with("death.fell.finish", who),
                (None, None) => Text::tr("death.fell.killer", vec![me]),
            };
        }
    }
    let key = format!("death.attack.{}", message_id(kind));
    if kind == "bad_respawn_point" {
        let link = Text::tr("chat.square_brackets", vec![Text::tr(format!("{key}.link"), vec![])]);
        return Text::tr(format!("{key}.message"), vec![me, link]);
    }
    if let Some(who) = blamed(g, &last) {
        return with(&key, who);
    }
    // getKillCredit
    let now = g.meta.world_age.max(0) as u64;
    match p.last_hurt_by.filter(|(_, t)| now.saturating_sub(*t) <= 100).and_then(|(a, _)| named(g, a)) {
        Some(c) => Text::tr(format!("{key}.player"), vec![me, c.name]),
        None => Text::tr(key, vec![me]),
    }
}

impl TenantRuntime {
    /// The death screen and the message in chat.
    pub(crate) fn announce_death(&self, g: &mut TenantInner, eid: i32) {
        let comp = self.compression();
        let dim = g.players.get(&eid).map_or(atomic_world::Dimension::OVERWORLD, |p| p.dimension);
        let shown = g.rules(dim).get_bool(super::gamerules::rule::SHOW_DEATH_MESSAGES);
        let msg = death_message(g, eid);
        let Some(p) = g.players.get_mut(&eid) else { return };
        p.combat.clear();
        p.last_death = Some((p.dimension, BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)));
        let screen = if shown { msg.clone() } else { Text::lit("") };
        let _ = p.tx.try_send(build_packet(play_cb::PLAYER_COMBAT_KILL, comp, |w| {
            w.write_varint(eid);
            screen.write_nbt(w);
        }));
        let name = p.username.clone();
        let said = super::english::english(&msg);
        tracing::info!(instance = self.whereabouts(), "{said}");
        g.push_log("INFO", said);
        if !shown {
            return;
        }
        let team = g.state.team_of(&name).cloned();
        let pkt = encode_system_chat_text(&msg, false, comp);
        for p in g.players.values() {
            let mate = team.as_ref().is_some_and(|t| t.members.contains(&p.username));
            let visible = match team.as_ref().map_or(0, |t| t.death) {
                0 => true,
                1 => false,
                2 => mate,
                _ => !mate,
            };
            if visible {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
    }
}
