//! What single kinds of mobs make of being hurt (`hurtServer` and `actuallyHurt` of their classes).

use super::birth::{be_born, Group, Reason};
use super::spawner::{free_of_liquid, placement_ok, rules, unobstructed};
use super::special::Special;
use super::{attribute, Rng};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::attributes::{attr, get_mut, Modifier, Op};
use crate::vanilla::damage_data::tag;
use crate::vanilla::living::{damage_id, damage_tags};
use crate::vanilla::nbt::Tag;
use crate::vanilla::player_hurt::Blame;
use atomic_protocol::items::item_name;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::block_collisions;
use uuid::Uuid;

fn in_tag(kind: u16, t: &str) -> bool {
    atomic_data::entity_tag_id_by_name(t).is_some_and(|t| atomic_data::entity_has_tag(t, kind))
}

pub(super) fn note(m: &WorldMob, k: &str) -> f64 {
    m.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get(k)).and_then(Tag::as_f64).unwrap_or(0.0)
}

/// Whether the armor of a wolf takes the damage for it.
pub(super) fn armor_absorbs(m: &WorldMob, tags: u64) -> bool {
    m.def().name == "wolf"
        && tags & tag::BYPASSES_WOLF_ARMOR == 0
        && m.equipment.as_ref().is_some_and(|e| !e[6].is_empty() && item_name(e[6].item_id) == "wolf_armor")
}

/// `Crackiness.byFraction`: which of the limits a share is below.
fn cracks(share: f32, limits: [f32; 3]) -> usize {
    limits.iter().filter(|t| share < **t).count()
}

const ARMOR: [f32; 3] = [0.95, 0.69, 0.32];
const GOLEM: [f32; 3] = [0.75, 0.5, 0.25];

impl TenantRuntime {
    /// Whether the kind takes this damage at all, and how much of it.
    pub(super) fn before_hurt(&self, g: &mut TenantInner, i: usize, amount: f32, dtype: i32, from: &Blame) -> Option<f32> {
        let tags = damage_tags(dtype);
        let is = |t: u64| tags & t != 0;
        let by = from.by.and_then(|a| g.mobs.iter().find(|m| m.entity_id == a)).map(|m| (m.def().name, m.entity_type_id));
        let arrow = from.direct.is_some_and(|d| g.arrows.iter().any(|a| a.entity_id == d));
        let living = from.direct.filter(|d| g.players.contains_key(d) || g.mobs.iter().any(|m| m.entity_id == *d));
        let struck_by = from.by.and_then(|a| g.players.get(&a)).map(|p| p.uuid);
        if super::raids::is_raider(g.mobs[i].def().name) {
            self.raid_bar(g, i);
        }
        let m = &mut g.mobs[i];
        match m.def().name {
            "wither" => {
                let resting = note(m, "Invul") > 0.0 && !is(tag::BYPASSES_INVULNERABILITY);
                let armored = m.health <= m.max_health() / 2.0 && arrow;
                if resting || armored || by.is_some_and(|b| b.0 == "wither" || in_tag(b.1, "wither_friends")) {
                    return None;
                }
            }
            "shulker" if arrow && note(m, "Peek") == 0.0 => return None,
            "allay" if struck_by.is_some() && m.owner_uuid == struck_by => return None,
            "enderman" if is(tag::IS_PROJECTILE) => {
                // It is gone before anything hits it.
                if let Some(Special::Enderman { flee, .. }) = m.ai.as_mut().map(|a| &mut a.special) {
                    *flee = true;
                }
                return None;
            }
            "armadillo" if super::beasts::scared(m) => return Some((amount - 1.0) / 2.0),
            "ghast" if struck_by.is_some() && dtype == damage_id("fireball") => return Some(1000.0),
            "panda" | "bat" => m.sitting = false,
            "guardian" | "elder_guardian" => {
                let me = m.entity_id;
                let moves = m.vx * m.vx + m.vz * m.vz > 1.0e-6;
                let Some(a) = living.filter(|_| !moves && !is(tag::AVOIDS_GUARDIAN_THORNS) && dtype != damage_id("thorns")) else { return Some(amount) };
                let back = Blame::of(g, Some(me));
                if g.players.contains_key(&a) {
                    self.hurt_player_by(g, a, 2.0, damage_id("thorns"), &back);
                } else if let Some(k) = super::index_of(g, a) {
                    self.hurt_mob_at(g, k, 2.0, damage_id("thorns"), &back);
                }
            }
            _ => {}
        }
        Some(amount)
    }

    /// `Wolf.actuallyHurt` with armor on.
    pub(super) fn wear_wolf_armor(&self, g: &mut TenantInner, i: usize, amount: f32) {
        let seed = g.world_for_mut(atomic_world::Dimension::Overworld).rand_u64();
        let m = &mut g.mobs[i];
        let (id, dim, at) = (m.entity_id, m.dimension, (m.x, m.y, m.z));
        let Some(e) = m.equipment.as_mut() else { return };
        let (old, max) = (e[6], e[6].max_durability());
        e[6].apply_durability_damage(amount.ceil() as u16, seed);
        let left = |damage: u16| max.saturating_sub(damage) as f32 / max.max(1) as f32;
        let broke = e[6].is_empty();
        let now = if broke { max } else { e[6].damage };
        if cracks(left(old.damage), ARMOR) != cracks(left(now), ARMOR) {
            g.play_sound(dim, at, "item.wolf_armor.crack", 6, 0.4, 1.0, None, self.compression());
        }
        if broke {
            // EquipmentSlot.BODY: event 65
            g.to_watchers(id, atomic_protocol::packets::encode_entity_event(id, 65, self.compression()));
        }
    }

    /// After a mob lost health.
    pub(super) fn after_hurt(&self, g: &mut TenantInner, i: usize, before: f32, from: &Blame) {
        let m = &mut g.mobs[i];
        let (id, dim, at) = (m.entity_id, m.dimension, [m.x, m.y, m.z]);
        let mut r = Rng(id as u64 ^ (g.meta.world_age as u64) << 20);
        let name = m.def().name;
        match name {
            "iron_golem" => {
                let max = m.max_health();
                if cracks(before / max, GOLEM) != cracks(m.health / max, GOLEM) {
                    g.play_sound(dim, (at[0], at[1], at[2]), "entity.iron_golem.damage", 6, 1.0, 1.0, None, self.compression());
                }
            }
            "squid" | "glow_squid" => {
                if name == "glow_squid" {
                    m.keep_mut().nbt.get_or_insert_with(Default::default).put("DarkTicksRemaining", Tag::Int(100));
                }
                if m.last_hurt_by.is_some() {
                    // spawnInk
                    let pitch = 1.0 + (r.f32() - r.f32()) * 0.2;
                    g.play_sound(dim, (at[0], at[1], at[2]), &format!("entity.{name}.squirt"), 6, 0.4, pitch, None, self.compression());
                    for _ in 0..30 {
                        let k = 0.3 + r.f64() * 2.0;
                        let d = [(r.f64() * 0.6 - 0.3) * k, -k, (r.f64() * 0.6 - 0.3) * k].map(|v| v as f32);
                        self.send_particles(g, dim, if name == "squid" { "squid_ink" } else { "glow_squid_ink" }, [at[0], at[1] + 0.5, at[2]], 0, d, 0.1);
                    }
                }
            }
            "horse" | "donkey" | "mule" | "llama" | "trader_llama" | "skeleton_horse" | "zombie_horse" if r.int(3) == 0 => {
                m.keep_mut().rears = 20;
            }
            "parrot" | "wolf" => m.sitting = false,
            "bee" => {
                if let Some(b) = super::bees::mind(m) {
                    b.pollinating = false;
                }
            }
            "enderman" if from.by.is_none() => {
                if let Some(Special::Enderman { flee, .. }) = m.ai.as_mut().map(|a| &mut a.special) {
                    *flee |= r.int(10) != 0;
                }
            }
            "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" => self.call_for_help(g, i, from, &mut r),
            "piglin" | "piglin_brute" | "hoglin" | "zoglin" => self.nether_hurt(g, i, from),
            "shulker" => {
                let bullet = from.direct.is_some_and(|d| g.arrows.iter().any(|a| a.entity_id == d && matches!(a.kind, crate::mob_ai::ProjectileKind::ShulkerBullet { .. })));
                self.shulker_hurt(g, i, bullet);
            }
            "camel" => self.beast_hurt(g, i, from),
            "armadillo" if m.ai.is_some() => self.beast_hurt(g, i, from),
            _ => {}
        }
    }

    fn beast_hurt(&self, g: &mut TenantInner, i: usize, from: &Blame) {
        let m = &g.mobs[i];
        let (id, dim, now) = (m.entity_id, m.dimension, g.meta.world_age.max(0) as u64);
        let burns = m.last_damage.is_some_and(|d| crate::vanilla::damage_data::has_tag(d.0, "panic_environmental_causes"));
        let mut c = super::Cx { rt: self, g, interner: &self.interner, id, i, dim, now };
        super::beasts::hurt(&mut c, from.by.is_some(), burns);
    }

    /// `Zombie.hurtServer`: others come to help on hard.
    fn call_for_help(&self, g: &mut TenantInner, i: usize, from: &Blame, r: &mut Rng) {
        let m = &g.mobs[i];
        let target = m.ai.as_ref().and_then(|a| a.target).or(from.by);
        let may = g.settings.difficulty == 3 && g.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_MOB_SPAWNING);
        let Some(target) = target.filter(|_| may) else { return };
        if r.f32() as f64 >= attribute(m, attr::SPAWN_REINFORCEMENTS) {
            return;
        }
        let (kind, dim) = (m.entity_type_id, m.dimension);
        let at = [m.x, m.y, m.z].map(|v| v.floor() as i32);
        let light = self.light(g);
        for _ in 0..50 {
            let mut off = || (7 + r.int(34)) * (r.int(3) - 1);
            let p = BlockPos::new(at[0] + off(), at[1] + off(), at[2] + off());
            let Some(w) = g.world_for(dim).filter(|w| w.is_ready(atomic_world::ChunkPos::from_block(p.x, p.z))) else { continue };
            if !placement_ok(w, kind, p) || !rules(w, kind, p, &light, false, r) {
                continue;
            }
            let mut z = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), kind, dim, p.x as f64, p.y as f64, p.z as f64);
            let near = |q: &crate::tenant::ConnectedPlayer| {
                q.dimension == dim && q.gamemode != 3 && (q.x - z.x).powi(2) + (q.y - z.y).powi(2) + (q.z - z.z).powi(2) < 49.0
            };
            let room = block_collisions(w, &crate::vanilla::dispenser::mob_box(&z)).is_empty();
            if g.players.values().any(near) || !unobstructed(g, &z) || !room || !free_of_liquid(w, &z) {
                continue;
            }
            let b = g.birth_at(dim, [z.x, z.y, z.z], Reason::Event);
            be_born(&mut z, &b, &mut Group::default(), r);
            let charge = |m: &mut WorldMob, id: &str, by: f64| {
                let l = get_mut(&mut m.ext_mut().attributes, attr::SPAWN_REINFORCEMENTS);
                let was = l.modifiers.iter().find(|x| x.id == id).map_or(0.0, |x| x.amount);
                l.modifiers.retain(|x| x.id != id);
                l.modifiers.push(Modifier { id: id.into(), amount: was + by, op: Op::AddValue });
            };
            charge(&mut z, "minecraft:reinforcement_callee_charge", -0.05f32 as f64);
            charge(&mut g.mobs[i], "minecraft:reinforcement_caller_charge", -0.05);
            z.anger_target = Some(target);
            self.add_mob(g, z);
            return;
        }
    }
}
