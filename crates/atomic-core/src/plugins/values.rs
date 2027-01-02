//! Between what plugins see and what the game has.

use crate::tenant::{ConnectedPlayer, TenantInner};
use crate::vanilla::nbt::{Compound, Tag, parse_snbt, to_snbt};
use atomic_plugin_api::{self as api, Error, ErrorCode};
use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use crate::worlds::config::Spot;
use atomic_world::{Dimension, DimensionKind, World};

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Invalid, message)
}

pub fn kind(d: api::Dimension) -> DimensionKind {
    match d {
        api::Dimension::Overworld => DimensionKind::Overworld,
        api::Dimension::TheNether => DimensionKind::TheNether,
        api::Dimension::TheEnd => DimensionKind::TheEnd,
    }
}

/// A dimension of a World that is there.
pub fn dimension(g: &TenantInner, world: api::World, d: api::Dimension) -> Result<Dimension, Error> {
    let kind = kind(d);
    let own = World::named(world.name());
    if g.worlds.has(own) { Ok(own.dimension(kind)) } else { Err(Error::new(ErrorCode::Gone, format!("There is no World {world}"))) }
}

pub fn api_dimension(d: Dimension) -> api::Dimension {
    match d.kind {
        DimensionKind::Overworld => api::Dimension::Overworld,
        DimensionKind::TheNether => api::Dimension::TheNether,
        DimensionKind::TheEnd => api::Dimension::TheEnd,
    }
}

pub fn api_world(d: Dimension) -> api::World {
    api::World::named(d.world.name()).unwrap_or_default()
}

pub fn api_position(d: Dimension, at: Spot) -> api::Position {
    api::Position { world: api_world(d), dimension: api_dimension(d), x: at.x, y: at.y, z: at.z, yaw: at.yaw, pitch: at.pitch }
}

pub fn world_info(g: &TenantInner, world: World) -> api::WorldInfo {
    let (spawn, realm) = (g.arrival(world), g.worlds.realm(world));
    let first = crate::worlds::config::WorldConfig { level: g.worlds.first.source.level, ..Default::default() };
    api::WorldInfo {
        world: api_world(spawn.dim),
        kind: realm.map_or(&first, |r| &r.config).type_name().into(),
        made_from: realm.and_then(|r| r.config.made_from.clone()),
        spawn: api_position(spawn.dim, spawn.at),
        players: g.players.values().filter(|p| p.dimension.world == world).count() as u32,
    }
}

pub fn pos(p: api::BlockPos) -> BlockPos {
    BlockPos::new(p.x, p.y, p.z)
}

pub fn api_pos(p: BlockPos) -> api::BlockPos {
    api::BlockPos::new(p.x, p.y, p.z)
}

pub fn block(state: u16) -> api::Block {
    let name = atomic_data::block_state::state_to_string(state);
    api::Block(if name.starts_with("minecraft:") { name } else { format!("minecraft:{name}") })
}

pub fn state(block: &api::Block) -> Result<u16, Error> {
    atomic_data::block_state::parse_block_state(&block.0).map_err(|_| invalid(format!("There is no block {block}")))
}

pub fn gamemode(mode: u8) -> api::GameMode {
    match mode {
        1 => api::GameMode::Creative,
        2 => api::GameMode::Adventure,
        3 => api::GameMode::Spectator,
        _ => api::GameMode::Survival,
    }
}

/// JSON is SNBT, too, so a component of a plugin goes the way of those in commands.
pub fn text(t: &api::Text) -> Text {
    let styled = t.color.is_some() || t.bold.is_some() || t.italic.is_some() || t.click_event.is_some() || t.hover_event.is_some() || t.font.is_some() || t.shadow_color.is_some();
    match &t.text {
        Some(plain) if !styled && t.extra.is_empty() && t.underlined.is_none() && t.strikethrough.is_none() && t.obfuscated.is_none() => {
            Text::lit(plain.clone())
        }
        _ => parse_snbt(&t.to_json()).map_or_else(|_| Text::lit(t.plain()), |tag| crate::vanilla::server_state::component(&tag)),
    }
}

/// Where the values of plugins are among the custom data of an item.
const DATA: &str = "atomicmc";

pub fn item(stack: &ItemStack) -> Option<api::Item> {
    if stack.is_empty() {
        return None;
    }
    let mut out = api::Item::new(format!("minecraft:{}", atomic_protocol::items::item_name(stack.item_id)));
    out.count = u32::from(stack.count);
    let nbt = crate::vanilla::entity_nbt::item_nbt(stack);
    if let Some(Tag::Compound(components)) = nbt.get("components") {
        for (name, value) in &components.0 {
            let mut value = value.clone();
            if let (true, Tag::Compound(custom)) = (name.trim_start_matches("minecraft:") == "custom_data", &mut value) {
                if let Some(Tag::Compound(data)) = custom.remove(DATA) {
                    out.data = data.0.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
                }
                if custom.is_empty() {
                    continue;
                }
            }
            out.components.insert(name.clone(), to_snbt(&value));
        }
    }
    Some(out)
}

/// One item of this kind; the count is up to the caller, because a stack holds fewer than a plugin may ask for.
pub fn stack(item: &api::Item) -> Result<ItemStack, Error> {
    let name = item.id.trim_start_matches("minecraft:");
    let id = atomic_data::item_id_by_name(name).filter(|i| *i != 0).ok_or_else(|| invalid(format!("There is no item {}", item.id)))?;
    let mut stack = ItemStack::new(i32::from(id), 1);
    let mut components = Compound::new();
    for (name, value) in &item.components {
        let tag = parse_snbt(value).map_err(|e| invalid(format!("The component {name} of {} cannot be read: {e}", item.id)))?;
        let name = if name.contains(':') { name.clone() } else { format!("minecraft:{name}") };
        components.put(name, tag);
    }
    if !item.data.is_empty() {
        let mut data = Compound::new();
        for (k, v) in &item.data {
            data.put(k.clone(), Tag::String(v.clone()));
        }
        let mut custom = match components.remove("minecraft:custom_data") {
            Some(Tag::Compound(c)) => c,
            _ => Compound::new(),
        };
        custom.put(DATA, Tag::Compound(data));
        components.put("minecraft:custom_data", Tag::Compound(custom));
    }
    crate::vanilla::cmd_items::apply_components(&mut stack, &components)
        .map_err(|e| invalid(format!("The components of {} make no sense: {e}", item.id)))?;
    Ok(stack)
}

/// The stacks an item with any count becomes.
pub fn stacks(item: &api::Item) -> Result<Vec<ItemStack>, Error> {
    let one = stack(item)?;
    if item.count > 10_000 {
        return Err(invalid("That is more than 10,000 items at once"));
    }
    let most = u32::from(one.max_stack_size().max(1));
    let mut left = item.count;
    let mut out = Vec::new();
    while left > 0 {
        let count = left.min(most);
        out.push(ItemStack { count: count as u8, ..one });
        left -= count;
    }
    Ok(out)
}

/// Whether a stack is what a plugin means: the same item with at least this data.
pub fn means(wanted: &api::Item, stack: &ItemStack) -> bool {
    let is = |s: &ItemStack| !s.is_empty() && atomic_protocol::items::item_name(s.item_id) == wanted.id.trim_start_matches("minecraft:");
    is(stack) && (wanted.data.is_empty() || item(stack).is_some_and(|i| wanted.data.iter().all(|(k, v)| i.data(k) == Some(v))))
}

/// Slots of the player's inventory as plugins count them, in the order of the vanilla `Inventory`.
pub fn slot(slot: u8) -> Option<usize> {
    Some(match slot {
        0..=8 => 36 + usize::from(slot),
        9..=35 => usize::from(slot),
        // Boots to helmet; the screen has them the other way round.
        36..=39 => 8 - usize::from(slot - 36),
        40 => 45,
        _ => return None,
    })
}

pub fn player(p: &ConnectedPlayer) -> api::Player {
    api::Player { id: api::PlayerId(p.uuid), name: p.username.clone() }
}

pub fn position(p: &ConnectedPlayer) -> api::Position {
    api::Position { world: api_world(p.dimension), dimension: api_dimension(p.dimension), x: p.x, y: p.y, z: p.z, yaw: p.yaw, pitch: p.pitch }
}

pub fn entity(g: &TenantInner, eid: i32) -> Option<api::Entity> {
    if let Some(p) = g.players.get(&eid) {
        let position = position(p);
        return Some(api::Entity { id: eid, uuid: p.uuid, kind: "minecraft:player".into(), position, player: Some(player(p)) });
    }
    let e = g.entity_view(eid)?;
    let (yaw, pitch) = g.rotation(eid);
    let position = api::Position { world: api_world(e.dim), dimension: api_dimension(e.dim), x: e.pos.0, y: e.pos.1, z: e.pos.2, yaw, pitch };
    Some(api::Entity { id: eid, uuid: e.uuid, kind: format!("minecraft:{}", e.type_name), position, player: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_survive_the_way_there_and_back() {
        crate::vanilla::components::install();
        let item = api::Item::new("compass")
            .name(api::Text::new("Go").gold())
            .lore(["to a \"place\"", "ä"])
            .glint(true)
            .with_data("menu", "lobby");
        let stack = stack(&item).unwrap();
        let back = super::item(&stack).unwrap();
        assert_eq!((back.id.as_str(), back.data("menu")), ("minecraft:compass", Some("lobby")));
        assert!(!back.components.contains_key("minecraft:custom_data"));
        assert!(back.components["minecraft:custom_name"].contains("Go"), "{:?}", back.components);
        assert_eq!(super::stack(&back).unwrap(), stack);
        assert!(means(&api::Item::new("minecraft:compass").with_data("menu", "lobby"), &stack));
        assert!(!means(&api::Item::new("compass").with_data("menu", "shop"), &stack));
    }

    #[test]
    fn large_counts_become_stacks() {
        let counts = |id: &str, n| stacks(&api::Item::new(id).count(n)).unwrap().iter().map(|s| s.count).collect::<Vec<_>>();
        assert_eq!(counts("diamond", 130), [64, 64, 2]);
        assert_eq!(counts("ender_pearl", 17), [16, 1]);
        assert!(stacks(&api::Item::new("nonsense")).is_err() && stacks(&api::Item::new("dirt").count(10_001)).is_err());
    }

    #[test]
    fn slots_are_those_of_vanilla() {
        let all: std::collections::BTreeSet<usize> = (0..=40).filter_map(slot).collect();
        assert_eq!((all.len(), slot(0), slot(9), slot(36), slot(39), slot(41)), (41, Some(36), Some(9), Some(8), Some(5), None));
    }

    #[test]
    fn blocks_have_full_names() {
        assert_eq!(block(state(&"oak_log[axis=x]".into()).unwrap()).0, "minecraft:oak_log[axis=x]");
        assert!(state(&"oak_lag".into()).is_err());
    }
}
