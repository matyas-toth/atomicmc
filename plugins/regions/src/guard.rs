//! Everything that is asked about before it happens.

use crate::look;
use crate::region::{Flag, Here, Region, Who};
use crate::{BYPASS, Messages, State};
use atomic_sdk::Entity;
use atomic_sdk::prelude::*;
use std::rc::Rc;

/// What needs a member to be used.
enum Kind {
    /// Everybody may use it: it is for the player alone.
    Free,
    Container,
    Use,
    Other,
}

fn kind(block: &Block) -> Kind {
    let name = block.name();
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let ends = |all: &[&str]| all.iter().any(|end| name.ends_with(end));
    match name {
        "crafting_table" | "ender_chest" | "enchanting_table" | "stonecutter" | "loom" | "grindstone"
        | "cartography_table" | "smithing_table" => Kind::Free,
        "chest" | "trapped_chest" | "barrel" | "furnace" | "blast_furnace" | "smoker" | "hopper" | "dispenser"
        | "dropper" | "crafter" | "brewing_stand" => Kind::Container,
        "lever" | "bell" => Kind::Use,
        _ if ends(&["shulker_box"]) => Kind::Container,
        _ if ends(&["_door", "_trapdoor", "_fence_gate", "_button", "_bed"]) => Kind::Use,
        _ => Kind::Other,
    }
}

/// Items that do nothing to a block. Whoever holds one and clicks the ground is not told about the region.
fn is_harmless(item: &Item) -> bool {
    let name = item.id.strip_prefix("minecraft:").unwrap_or(&item.id);
    ["sword", "bow", "shield", "trident", "potion", "apple", "bread", "pearl", "map", "compass", "stew", "rocket"]
        .iter()
        .any(|end| name.ends_with(end))
        || ["cooked_", "golden_carrot", "spyglass", "goat_horn"].iter().any(|start| name.starts_with(start))
}

/// Items that put an entity next to the block they are used on.
fn puts_an_entity(item: &Item) -> bool {
    let name = item.id.strip_prefix("minecraft:").unwrap_or(&item.id);
    matches!(name, "painting" | "item_frame" | "glow_item_frame" | "armor_stand" | "end_crystal")
        || ["_spawn_egg", "minecart", "_boat", "_raft"].iter().any(|end| name.ends_with(end))
}

/// What is a thing rather than a creature.
fn is_thing(entity: &Entity) -> bool {
    let name = entity.kind.strip_prefix("minecraft:").unwrap_or(&entity.kind);
    matches!(name, "painting" | "item_frame" | "glow_item_frame" | "armor_stand" | "end_crystal" | "leash_knot")
        || is_vehicle(name)
}

fn is_vehicle(name: &str) -> bool {
    ["minecart", "_boat", "_raft"].iter().any(|end| name.ends_with(end))
}

/// Those anybody may fight, everywhere.
fn is_monster(entity: &Entity) -> bool {
    let name = entity.kind.strip_prefix("minecraft:").unwrap_or(&entity.kind);
    matches!(
        name,
        "blaze"
            | "bogged"
            | "breeze"
            | "cave_spider"
            | "creaking"
            | "creeper"
            | "drowned"
            | "elder_guardian"
            | "ender_dragon"
            | "enderman"
            | "endermite"
            | "evoker"
            | "ghast"
            | "giant"
            | "guardian"
            | "hoglin"
            | "husk"
            | "illusioner"
            | "magma_cube"
            | "phantom"
            | "piglin"
            | "piglin_brute"
            | "pillager"
            | "ravager"
            | "shulker"
            | "silverfish"
            | "skeleton"
            | "slime"
            | "spider"
            | "stray"
            | "vex"
            | "vindicator"
            | "warden"
            | "witch"
            | "wither"
            | "wither_skeleton"
            | "zoglin"
            | "zombie"
            | "zombie_villager"
            | "zombified_piglin"
    )
}

/// The blocks next to one: to the south, west, north and east, as a yaw counts them, then above and below.
const SIDES: [(i32, i32, i32); 6] = [(0, 0, 1), (-1, 0, 0), (0, 0, -1), (1, 0, 0), (0, 1, 0), (0, -1, 0)];

fn beside(pos: BlockPos, side: usize) -> BlockPos {
    let (x, y, z) = SIDES[side];
    pos.offset(x, y, z)
}

impl State {
    fn who<'a>(&self, player: &'a Player) -> Who<'a> {
        Who { player, by_permission: !self.visitors.borrow().contains(&player.id) }
    }

    /// Regions do not count for them. This asks the server, so it comes after everything else.
    fn passes(&self, player: &Player) -> bool {
        !self.visitors.borrow().contains(&player.id) && player.has(BYPASS)
    }

    /// Whether a player may not do something at a place.
    fn stops(&self, player: &Player, space: Space, pos: BlockPos, flags: &[Flag]) -> bool {
        !self.regions.is_empty()
            && self.regions.at(space, pos, |here| !here.lets(&self.who(player), flags))
            && !self.passes(player)
    }

    /// A new block can reach into a region next to it, or into what is in there.
    fn stops_block(&self, e: &BlockPlace) -> bool {
        let space = e.world.at(e.dimension);
        let stops = |pos| self.stops(&e.player, space, pos, &[Flag::Build]);
        if stops(e.pos) {
            return true;
        }
        let is = |pos, kind: &str| space.block(pos).is_ok_and(|b| b.is(kind));
        let name = e.block.name();
        if name.ends_with("_bed") {
            // Its head lies where the player looks.
            let side = e.player.info().map_or(0, |i| (i.position.yaw / 90.0).round().rem_euclid(4.0) as usize);
            return stops(beside(e.pos, side));
        }
        if name.ends_with("_door") {
            return stops(beside(e.pos, 4));
        }
        if name.ends_with("chest") {
            // Two chests become one, which would open that in the region.
            return (0..4).any(|side| {
                is(beside(e.pos, side), name)
                    && self.stops(&e.player, space, beside(e.pos, side), &[Flag::Containers, Flag::Build])
            });
        }
        // A hopper empties what is above it.
        e.block.is("hopper") && self.stops(&e.player, space, beside(e.pos, 4), &[Flag::Containers, Flag::Build])
    }

    /// Whether blocks, water or fire may get from one place to another.
    fn flows(&self, here: &Here, there: &Here, flag: Flag) -> bool {
        here.flag(flag).map_or_else(|| here.is_within(there), |(allowed, _)| allowed)
    }

    /// Whether the border of a region keeps somebody from going somewhere, and what they hear.
    fn border(&self, player: &Player, from: (Space, BlockPos), to: (Space, BlockPos)) -> Option<Text> {
        if self.regions.is_empty() {
            return None;
        }
        let who = self.who(player);
        let closed = |flag, at: (Space, BlockPos), other: (Space, BlockPos)| {
            let by = |here: &Here, beyond: &dyn Fn(&Region) -> bool| match here.flag(flag) {
                Some((false, region)) if !region.is_global() && !beyond(region) && !who.is_member(region) => {
                    Some(region.name.clone())
                }
                _ => None,
            };
            if at.0 == other.0 {
                self.regions.several(at.0, [at.1, other.1], |[here, there]| by(here, &|r| there.has(r)))
            } else {
                self.regions.at(at.0, at.1, |here| by(here, &|_| false))
            }
        };
        let why = if let Some(name) = closed(Flag::Entry, to, from) {
            format!("You may not enter {name}")
        } else {
            format!("You may not leave {}", closed(Flag::Exit, from, to)?)
        };
        (!self.passes(player)).then(|| look::plain(&why))
    }

    /// Greetings and farewells.
    fn crossed(&self, player: &Player, from: Option<(Space, BlockPos)>, to: (Space, BlockPos)) {
        let speaks = |r: &Region| r.greeting.is_some() || r.farewell.is_some();
        let inside = |at: (Space, BlockPos)| -> Vec<(String, Option<String>, Option<String>)> {
            let all = |here: &Here| {
                here.regions()
                    .iter()
                    .filter(|r| speaks(r))
                    .map(|r| (r.name.clone(), r.greeting.clone(), r.farewell.clone()))
                    .collect()
            };
            self.regions.at(at.0, at.1, all)
        };
        if self.regions.is_empty() {
            return;
        }
        let (before, now) = (from.map(inside).unwrap_or_default(), inside(to));
        let missing = |all: &[(String, _, _)], name: &str| {
            !all.iter().any(|r: &(String, Option<String>, Option<String>)| r.0 == name)
        };
        before
            .iter()
            .filter(|r| missing(&now, &r.0))
            .filter_map(|r| r.2.as_ref())
            .for_each(|text| player.tell(look::plain(text)));
        now.iter()
            .filter(|r| missing(&before, &r.0))
            .filter_map(|r| r.1.as_ref())
            .for_each(|text| player.tell(look::plain(text)));
    }
}

fn place(p: &Position) -> (Space, BlockPos) {
    (p.space(), p.block())
}

pub fn setup(app: &mut App, state: &Rc<State>, messages: Messages) {
    let Messages { protected, no_fighting } = messages;
    let (protected, no_fighting) = (look::plain(&protected), look::plain(&no_fighting));

    blocks(app, state, &protected);
    entities(app, state, &protected, &no_fighting);
    nature(app, state);
    players(app, state);
}

fn blocks(app: &mut App, state: &Rc<State>, protected: &Text) {
    let (s, why) = (state.clone(), protected.clone());
    app.before::<BlockBreak>(move |e| {
        if s.stops(&e.player, e.world.at(e.dimension), e.pos, &[Flag::Build]) {
            e.deny(why.clone());
        }
    });
    let (s, why) = (state.clone(), protected.clone());
    app.before::<BlockPlace>(move |e| {
        if s.stops_block(e) {
            e.deny(why.clone());
        }
    });
    let (s, why) = (state.clone(), protected.clone());
    app.before::<BlockUse>(move |e| {
        let space = e.world.at(e.dimension);
        let flags: &[Flag] = match kind(&e.block) {
            Kind::Free => return,
            Kind::Container => &[Flag::Containers, Flag::Build],
            Kind::Use => &[Flag::Use, Flag::Build],
            Kind::Other => &[Flag::Build],
        };
        let other = matches!(kind(&e.block), Kind::Other);
        if s.stops(&e.player, space, e.pos, flags) {
            // An empty hand or a sword does nothing to most blocks, and a click on the ground is no reason for a message.
            if other && e.item.as_ref().is_none_or(is_harmless) { e.deny_silently() } else { e.deny(why.clone()) }
        } else if e.item.as_ref().is_some_and(puts_an_entity)
            && (0..6).any(|side| s.stops(&e.player, space, beside(e.pos, side), &[Flag::Build]))
        {
            e.deny(why.clone());
        }
    });
}

fn entities(app: &mut App, state: &Rc<State>, protected: &Text, no_fighting: &Text) {
    let (s, why) = (state.clone(), protected.clone());
    app.before::<EntityUse>(move |e| {
        let name = e.entity.kind.strip_prefix("minecraft:").unwrap_or(&e.entity.kind);
        let flags: &[Flag] =
            if is_thing(&e.entity) && !is_vehicle(name) { &[Flag::Build] } else { &[Flag::Use, Flag::Build] };
        let at = e.entity.position;
        if e.entity.player.is_none() && s.stops(&e.player, at.space(), at.block(), flags) {
            e.deny(why.clone());
        }
    });

    // What a player hits. They hear why.
    let (s, why, peace) = (state.clone(), protected.clone(), no_fighting.clone());
    app.before::<EntityAttack>(move |e| {
        let at = e.entity.position;
        if e.entity.player.is_some() {
            if s.is_peaceful(&at, &e.player) {
                e.deny(peace.clone());
            }
        } else if s.spares(&e.entity, &e.player) {
            e.deny(why.clone());
        }
    });

    // What is hurt in any other way, such as by an arrow.
    let s = state.clone();
    app.before::<EntityDamage>(move |e| {
        if s.regions.is_empty() {
            return;
        }
        let at = e.entity.position;
        let blast = e.cause.contains("explosion") || e.cause == "minecraft:fireworks";
        let denied = match e.attacker.as_ref() {
            _ if blast && is_thing(&e.entity) => {
                !s.regions.at(at.space(), at.block(), |here| here.allows(Flag::Explosions, false))
            }
            Some(Entity { player: Some(player), .. }) => s.spares(&e.entity, player),
            Some(_) if is_thing(&e.entity) => {
                !s.regions.at(at.space(), at.block(), |here| here.allows(Flag::MobGriefing, false))
            }
            _ => false,
        };
        if denied {
            e.deny_silently();
        }
    });

    let s = state.clone();
    app.before::<PlayerDamage>(move |e| {
        // `/kill` and the void reach everybody.
        if s.regions.is_empty() || matches!(e.cause.as_str(), "minecraft:generic_kill" | "minecraft:out_of_world") {
            return;
        }
        let Ok(info) = e.player.info() else { return };
        let at = info.position;
        let allows = |flag| s.regions.at(at.space(), at.block(), |here| here.allows(flag, true));
        let denied = !allows(Flag::Damage)
            || match &e.attacker {
                Some(Entity { player: Some(other), .. }) => other.id != e.player.id && s.is_peaceful(&at, other),
                Some(_) => !allows(Flag::MobDamage),
                None => false,
            };
        if denied {
            e.deny_silently();
        }
    });
}

impl State {
    /// Whether a region keeps a player from hurting this.
    fn spares(&self, entity: &Entity, player: &Player) -> bool {
        let flags: &[Flag] = if is_thing(entity) { &[Flag::Build] } else { &[Flag::Animals, Flag::Build] };
        let at = entity.position;
        !is_monster(entity) && self.stops(player, at.space(), at.block(), flags)
    }

    /// Whether players cannot hurt each other, as one of them stands where that is not allowed.
    fn is_peaceful(&self, victim: &Position, attacker: &Player) -> bool {
        let peaceful = |at: &Position| self.regions.at(at.space(), at.block(), |here| !here.allows(Flag::Pvp, true));
        !self.regions.is_empty() && (peaceful(victim) || attacker.info().is_ok_and(|i| peaceful(&i.position)))
    }
}

/// What nobody does, or what mobs do.
fn nature(app: &mut App, state: &Rc<State>) {
    let s = state.clone();
    app.before::<Explosion>(move |e| {
        let space = e.world.at(e.dimension);
        let spared = |pos: &BlockPos| !s.regions.at(space, *pos, |here| here.allows(Flag::Explosions, false));
        if !s.regions.is_empty() && e.blocks.iter().any(spared) {
            e.blocks.retain(|pos| !spared(pos));
        }
    });
    let s = state.clone();
    app.before::<LiquidFlow>(move |e| {
        if !s.regions.is_empty()
            && !s
                .regions
                .several(e.world.at(e.dimension), [e.to, e.from], |[to, from]| s.flows(to, from, Flag::Liquids))
        {
            e.deny_silently();
        }
    });
    let s = state.clone();
    app.before::<PistonMove>(move |e| {
        let space = e.world.at(e.dimension);
        let fits = |pos: &BlockPos| {
            s.regions.several(space, [*pos, e.pos], |[here, piston]| s.flows(here, piston, Flag::Pistons))
        };
        if !s.regions.is_empty() && !e.blocks.iter().chain(&e.to).chain(&e.breaks).all(fits) {
            e.deny_silently();
        }
    });
    let s = state.clone();
    app.before::<BlockFire>(move |e| {
        let space = e.world.at(e.dimension);
        let denied = match &e.player {
            Some(player) => s.stops(player, space, e.pos, &[Flag::Build]),
            None => !s.regions.is_empty() && !s.regions.at(space, e.pos, |here| here.allows(Flag::Fire, false)),
        };
        if denied {
            e.deny_silently();
        }
    });
    let s = state.clone();
    app.before::<EntityChangeBlock>(move |e| {
        let space = e.world.at(e.dimension);
        let denied = match e.entity.as_ref() {
            Some(Entity { player: Some(player), .. }) => s.stops(player, space, e.pos, &[Flag::Build]),
            other => {
                // Villagers work and sheep graze, unless the flag says no.
                let works = other.is_some_and(|e| e.is("villager") || e.is("sheep"));
                !s.regions.is_empty() && !s.regions.at(space, e.pos, |here| here.allows(Flag::MobGriefing, works))
            }
        };
        if denied {
            e.deny_silently();
        }
    });
    let s = state.clone();
    app.before::<MobSpawn>(move |e| {
        let (space, pos) = place(&e.position);
        if !s.regions.is_empty() && !s.regions.at(space, pos, |here| here.allows(Flag::MobSpawning, true)) {
            e.deny_silently();
        }
    });
}

/// Who comes and goes.
fn players(app: &mut App, state: &Rc<State>) {
    let s = state.clone();
    app.before::<PlayerMove>(move |e| {
        let space = e.world.at(e.dimension);
        if let Some(why) = s.border(&e.player, (space, e.from), (space, e.to)) {
            e.deny(why);
        }
    });
    let s = state.clone();
    app.before::<PlayerTeleport>(move |e| {
        // Somebody with the right to do so sends them.
        if matches!(e.cause, TeleportCause::Command | TeleportCause::Action | TeleportCause::Spectate) {
            return;
        }
        if let Some(why) = s.border(&e.player, place(&e.from), place(&e.to)) {
            e.deny(why);
        }
    });
    let s = state.clone();
    app.after::<PlayerMove>(move |e| {
        let space = e.world.at(e.dimension);
        s.crossed(&e.player, Some((space, e.from)), (space, e.to));
    });
    let s = state.clone();
    app.after::<PlayerTeleport>(move |e| s.crossed(&e.player, Some(place(&e.from)), place(&e.to)));
    let s = state.clone();
    app.after::<PlayerJoin>(move |e| {
        if let Ok(info) = e.player.info() {
            s.crossed(&e.player, None, place(&info.position));
        }
    });
    let s = state.clone();
    app.after::<PlayerLeave>(move |e| {
        s.visitors.borrow_mut().remove(&e.player.id);
    });
}
