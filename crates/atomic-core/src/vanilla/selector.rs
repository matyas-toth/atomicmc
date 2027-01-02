//! Vanilla entity selectors (`EntitySelectorParser` / `EntitySelector`) over a tenant's entities.
//!
//! AtomicMC keeps entities in compact per-kind collections (players, mobs, vehicles, items, TNT,
//! projectiles, clouds). Selectors resolve over a unified, transient [`EntityView`] list built on
//! demand, so no extra per-entity storage is needed.

use atomic_protocol::text::Text;
use atomic_world::{ChunkPos, Dimension};
use rustc_hash::FxHashMap;
use uuid::Uuid;

use super::args::{RangeF, RangeI, Source};
use super::entity_state::{anywhere, in_order};
use crate::mob_ai::VehicleKind;
use crate::tenant::TenantInner;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    Player,
    Mob,
    Vehicle,
    Item,
    Tnt,
    XpOrb,
    FallingBlock,
    Projectile,
    Generic,
}

#[derive(Debug, Clone)]
pub struct EntityView {
    pub kind: EntityKind,
    pub eid: i32,
    pub uuid: Uuid,
    /// Registry path, e.g. `"cow"`, `"player"`, `"item"`.
    pub type_name: &'static str,
    pub dim: Dimension,
    pub pos: (f64, f64, f64),
    pub width: f64,
    pub height: f64,
    /// Player name or custom name.
    pub name: Option<String>,
    pub gamemode: Option<u8>,
    pub xp_level: Option<i32>,
    pub alive: bool,
    pub tags: Vec<String>,
    /// Translation key used for the display name when there is no custom/player name
    /// (item entities use their item's description id).
    pub display_key: Option<String>,
    /// Prefix, suffix and colour of the entity's team.
    /// The custom name when it is more than text (see `raw_name`).
    pub styled: Option<Box<str>>,
    pub affix: Option<Box<(Text, Text, Option<&'static str>)>>,
}

impl EntityView {
    /// Vanilla `getDisplayName()` flattened: player name, custom name, else `entity.minecraft.<type>`.
    pub fn display_name(&self) -> Text {
        self.decorated(false)
    }

    /// `ScoreHolder.getFeedbackDisplayName`: hovering tells the name scores are kept under.
    pub fn holder_display(&self) -> Text {
        self.decorated(true)
    }

    fn decorated(&self, holder: bool) -> Text {
        let plain = self.plain_name();
        let name = match self.affix.as_deref() {
            // PlayerTeam.formatNameForTeam
            Some((p, s, color)) => {
                let t = Text::Concat(vec![p.clone(), plain.clone(), s.clone()]);
                match color {
                    Some(c) => t.color(c),
                    None => t,
                }
            }
            None => plain.clone(),
        };
        let id = self.uuid.to_string();
        let (own, name) = match (self.kind, &self.name) {
            // Player.decorateDisplayNameComponent
            (EntityKind::Player, Some(n)) => (n.as_str(), name.suggest(&format!("/tell {n} "))),
            _ => (id.as_str(), name),
        };
        let name = if holder { name.hover_text(&Text::lit(own)) } else { name.hover_entity(self.type_name, self.uuid, &plain) };
        name.insertion(own)
    }

    /// `Entity.getName`
    pub fn plain_name(&self) -> Text {
        if let Some(n) = &self.styled {
            return super::cmd_more::shown_name(n);
        }
        match &self.name {
            Some(n) => Text::lit(n.clone()),
            None => match &self.display_key {
                Some(k) => Text::tr(k.clone(), vec![]),
                None => Text::tr(format!("entity.minecraft.{}", self.type_name), vec![]),
            },
        }
    }

    pub fn dist_sqr(&self, p: (f64, f64, f64)) -> f64 {
        let (dx, dy, dz) = (self.pos.0 - p.0, self.pos.1 - p.1, self.pos.2 - p.2);
        dx * dx + dy * dy + dz * dz
    }

    fn bbox(&self) -> [f64; 6] {
        let hw = self.width / 2.0;
        [self.pos.0 - hw, self.pos.1, self.pos.2 - hw, self.pos.0 + hw, self.pos.1 + self.height, self.pos.2 + hw]
    }
}

/// Vanilla `Item.getDescriptionId()`: block items use `block.minecraft.<block>`.
pub fn item_description_id(item_id: i32) -> String {
    let def = atomic_data::item_def(item_id.max(0) as u16);
    if atomic_data::block_id_by_name(def.name).is_some() && def.name != "air" {
        format!("block.minecraft.{}", def.name)
    } else {
        format!("item.minecraft.{}", def.name)
    }
}

/// `Item.getName` as a translation key: potions are called after what is in them.
pub fn item_name_key(s: &atomic_protocol::items::ItemStack) -> String {
    let key = item_description_id(s.item_id);
    let n = atomic_data::item_def(s.item_id.max(0) as u16).name;
    if let Some(c) = s.component("base_color").filter(|_| n == "shield") {
        return format!("{key}.{}", c.trim_matches('"'));
    }
    if n == "compass" && s.component("lodestone_tracker").is_some() {
        return "item.minecraft.lodestone_compass".into();
    }
    if !matches!(n, "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow") {
        return key;
    }
    let p = s.potion().and_then(|p| atomic_data::POTIONS.iter().find(|d| d.id == p)).map_or("empty", |p| p.name);
    format!("{key}.effect.{}", p.trim_start_matches("long_").trim_start_matches("strong_"))
}

fn entity_dims(type_name: &str) -> (f64, f64) {
    super::entity_data::VANILLA_ENTITY_TYPES
        .iter()
        .find(|t| t.name == type_name)
        .map(|t| (t.width as f64, t.height as f64))
        .unwrap_or((0.6, 1.8))
}

fn static_name(name: &str) -> &'static str {
    atomic_data::entity_id_by_name(name)
        .and_then(atomic_data::entity_def)
        .map(|d| d.name)
        .unwrap_or("unknown")
}

fn player_view(p: &crate::tenant::ConnectedPlayer) -> EntityView {
    EntityView {
        affix: None,
        styled: None,
        kind: EntityKind::Player,
        eid: p.entity_id,
        uuid: p.uuid,
        type_name: "player",
        dim: p.dimension,
        pos: (p.x, p.y, p.z),
        width: 0.6,
        height: 1.8,
        name: Some(p.username.clone()),
        gamemode: Some(p.gamemode),
        xp_level: Some(p.vitals.xp_level),
        alive: p.vitals.health > 0.0,
        tags: p.tags.clone(),
        display_key: None,
    }
}

fn mob_view(m: &crate::mob_ai::WorldMob) -> EntityView {
    let fancy = |n: &str| n.starts_with(['{', '[']);
    let def = m.def();
    EntityView {
        kind: EntityKind::Mob,
        eid: m.entity_id,
        uuid: m.uuid,
        type_name: def.name,
        dim: m.dimension,
        pos: (m.x, m.y, m.z),
        width: def.width as f64 * if m.is_baby { 0.5 } else { 1.0 },
        height: def.height as f64 * if m.is_baby { 0.5 } else { 1.0 },
        name: m.custom_name().map(|n| if fancy(n) { super::cmd_more::shown_name(n).to_plain() } else { n.to_string() }),
        gamemode: None,
        xp_level: None,
        alive: m.health > 0.0 && !crate::mob::dragon::state(m).is_some_and(|d| d.beaten()),
        tags: m.tags().to_vec(),
        display_key: super::villager::villager(m).filter(|_| def.name == "villager").map(|v| v.name_key()),
        affix: None,
        styled: m.custom_name().filter(|n| fancy(n)).map(Into::into),
    }
}

fn vehicle_view(v: &crate::mob_ai::VehicleEntity) -> EntityView {
    let tn = atomic_data::entity_def(v.entity_type_id).map(|d| d.name).unwrap_or(match v.kind {
        VehicleKind::Boat => "oak_boat",
        VehicleKind::Minecart => "minecart",
        VehicleKind::ChestMinecart => "chest_minecart",
        VehicleKind::HopperMinecart => "hopper_minecart",
        _ => "minecart",
    });
    let (w, h) = entity_dims(tn);
    EntityView {
        affix: None,
        styled: None,
        kind: EntityKind::Vehicle,
        eid: v.entity_id,
        uuid: v.uuid,
        type_name: tn,
        dim: v.dimension,
        pos: (v.x, v.y, v.z),
        width: w,
        height: h,
        name: None,
        gamemode: None,
        xp_level: None,
        alive: true,
        tags: Vec::new(),
        display_key: None,
    }
}

fn item_view(it: &crate::mob_ai::DroppedItemEntity) -> EntityView {
    EntityView {
        kind: EntityKind::Item,
        eid: it.entity_id,
        uuid: it.uuid,
        type_name: "item",
        dim: it.dimension,
        pos: (it.x, it.y, it.z),
        width: 0.25,
        height: 0.25,
        name: None,
        gamemode: None,
        xp_level: None,
        alive: true,
        tags: Vec::new(),
        display_key: Some(item_name_key(&it.item)),
        affix: None,
        styled: None,
    }
}

fn tnt_view(t: &crate::mob_ai::PrimedTntEntity) -> EntityView {
    EntityView {
        affix: None,
        styled: None,
        kind: EntityKind::Tnt,
        eid: t.entity_id,
        uuid: t.uuid,
        type_name: "tnt",
        dim: t.dimension,
        pos: (t.x, t.y, t.z),
        width: 0.98,
        height: 0.98,
        name: None,
        gamemode: None,
        xp_level: None,
        alive: true,
        tags: Vec::new(),
        display_key: None,
    }
}

fn falling_view(f: &crate::mob_ai::FallingBlockEntity) -> EntityView {
    EntityView {
        kind: EntityKind::FallingBlock,
        eid: f.entity_id,
        uuid: f.uuid,
        type_name: "falling_block",
        dim: f.dimension,
        pos: (f.x, f.y, f.z),
        width: 0.98,
        height: 0.98,
        name: None,
        gamemode: None,
        xp_level: None,
        alive: true,
        tags: Vec::new(),
        display_key: None,
        affix: None,
        styled: None,
    }
}

fn orb_view(o: &crate::mob_ai::ExperienceOrbEntity) -> EntityView {
    EntityView {
        affix: None,
        styled: None,
        kind: EntityKind::XpOrb,
        eid: o.entity_id,
        uuid: o.uuid,
        type_name: "experience_orb",
        dim: o.dimension,
        pos: (o.x, o.y, o.z),
        width: 0.5,
        height: 0.5,
        name: None,
        gamemode: None,
        xp_level: None,
        alive: true,
        tags: Vec::new(),
        display_key: None,
    }
}

fn projectile_view(a: &crate::mob_ai::ArrowProjectile) -> EntityView {
    let tn = a.type_name();
    let (w, h) = entity_dims(tn);
    EntityView {
        kind: EntityKind::Projectile,
        eid: a.entity_id,
        uuid: a.uuid,
        type_name: static_name(tn),
        dim: a.dimension,
        pos: (a.x, a.y, a.z),
        width: w,
        height: h,
        name: None,
        gamemode: None,
        xp_level: None,
        alive: true,
        tags: Vec::new(),
        display_key: None,
        affix: None,
        styled: None,
    }
}

fn generic_view(ge: &crate::mob_ai::GenericEntity) -> EntityView {
    let tn = atomic_data::entity_def(ge.entity_type_id).map(|d| d.name).unwrap_or("marker");
    let (w, h) = entity_dims(tn);
    EntityView {
        affix: None,
        styled: None,
        kind: EntityKind::Generic,
        eid: ge.entity_id,
        uuid: ge.uuid,
        type_name: tn,
        dim: ge.dimension,
        pos: (ge.x, ge.y, ge.z),
        width: w,
        height: h,
        name: ge
            .nbt
            .as_ref()
            .and_then(|c| c.get("CustomName"))
            .and_then(|t| t.as_str())
            .map(str::to_string),
        gamemode: None,
        xp_level: None,
        alive: true,
        tags: Vec::new(),
        display_key: None,
    }
}

impl TenantInner {
    /// The view of one entity.
    /// `Entity.getEyeHeight`
    pub fn eye_height(&self, e: &EntityView) -> f64 {
        match e.kind {
            EntityKind::Player => self.players.get(&e.eid).map_or(1.62f32 as f64, |p| super::player_move::dims(p).2),
            EntityKind::Mob => self.mob(e.eid).map_or(0.0, |m| crate::mob::dims(m).2),
            _ => super::entity_data::VANILLA_ENTITY_TYPES.iter().find(|t| t.name == e.type_name).map_or(0.0, |t| t.eye_height as f64),
        }
    }

    /// Yaw and pitch of an entity.
    pub fn rotation(&self, eid: i32) -> (f32, f32) {
        if let Some(p) = self.players.get(&eid) {
            return (p.yaw, p.pitch);
        }
        if let Some(m) = self.mob(eid) {
            return (m.yaw, m.pitch());
        }
        if let Some(v) = self.vehicles.iter().find(|v| v.entity_id == eid) {
            return (v.yaw, v.pitch);
        }
        super::entity_state::by_id(&self.generic_entities, eid, |e| e.entity_id).map_or((0.0, 0.0), |e| (e.yaw, e.pitch))
    }

    pub fn entity_view(&self, eid: i32) -> Option<EntityView> {
        if let Some(p) = self.players.get(&eid) {
            return Some(self.dressed(player_view(p), None));
        }
        macro_rules! look {
            ($how:ident: $($list:ident => $view:ident),*) => {$(
                if let Some(x) = $how(&self.$list, eid, |x| x.entity_id) {
                    return Some(self.dressed($view(x), None));
                }
            )*};
        }
        macro_rules! every_list {
            ($how:ident) => {
                look!($how: mobs => mob_view, vehicles => vehicle_view, dropped_items => item_view, primed_tnts => tnt_view,
                    falling_blocks => falling_view, xp_orbs => orb_view, arrows => projectile_view);
                if let Some(x) = $how(&self.generic_entities, eid, |x| x.entity_id) {
                    return Some(self.dressed(generic_view(x), x.nbt.as_deref()));
                }
            };
        }
        // Only when it is in none of the lists where its id says, they are gone through one by one.
        every_list!(in_order);
        every_list!(anywhere);
        None
    }

    pub fn entity_view_by_uuid(&self, uuid: Uuid) -> Option<EntityView> {
        if let Some(p) = self.players.values().find(|p| p.uuid == uuid) {
            return Some(self.dressed(player_view(p), None));
        }
        macro_rules! look {
            ($($list:ident),*) => {
                None$(.or_else(|| self.$list.iter().find(|x| x.uuid == uuid).map(|x| x.entity_id)))*
            };
        }
        let id = look!(
            mobs, vehicles, dropped_items, primed_tnts, falling_blocks, xp_orbs, arrows, generic_entities
        );
        id.and_then(|id| self.entity_view(id))
    }

    /// Build transient views of every entity in this tenant (all dimensions).
    pub fn entity_views(&self) -> Vec<EntityView> {
        self.entity_views_of(|_, _, _| true)
    }

    /// The same for all players, and what else is `wanted` by id, dimension and position. A view takes far longer to
    /// make than to refuse, and other Worlds can have thousands of entities.
    fn entity_views_of(&self, mut wanted: impl FnMut(i32, Dimension, [f64; 2]) -> bool) -> Vec<EntityView> {
        let mut players: Vec<_> = self.players.values().collect();
        players.sort_unstable_by_key(|p| p.entity_id);
        let mut out: Vec<EntityView> = players.into_iter().map(|p| self.dressed(player_view(p), None)).collect();
        macro_rules! take {
            ($($list:ident => $view:ident),*) => {$(
                for x in &self.$list {
                    if wanted(x.entity_id, x.dimension, [x.x, x.z]) {
                        out.push(self.dressed($view(x), None));
                    }
                }
            )*};
        }
        take!(
            mobs => mob_view, vehicles => vehicle_view, dropped_items => item_view, primed_tnts => tnt_view,
            falling_blocks => falling_view, xp_orbs => orb_view, arrows => projectile_view
        );
        for x in &self.generic_entities {
            if wanted(x.entity_id, x.dimension, [x.x, x.z]) {
                out.push(self.dressed(generic_view(x), x.nbt.as_deref()));
            }
        }
        out
    }

    /// A view with what is kept beside the entity itself: its name and tags, where they are not its own, and its team.
    /// `own` is the NBT it carries.
    fn dressed(&self, mut e: EntityView, own: Option<&super::nbt::Compound>) -> EntityView {
        if !matches!(e.kind, EntityKind::Player | EntityKind::Mob) {
            if let Some(c) = self.extras.get(&e.eid).map(|c| &**c).or(own) {
                e.tags = super::entity_state::tags_in(c);
                if let Some(n) = c.get("CustomName") {
                    e.name = Some(super::server_state::component(n).to_plain());
                    e.styled = (!matches!(n, super::nbt::Tag::String(_))).then(|| super::server_state::raw_name(n).into());
                }
            }
        }
        if !self.state.teams.is_empty() {
            let id = if e.kind == EntityKind::Player { e.name.clone().unwrap_or_default() } else { e.uuid.to_string() };
            e.affix = self.state.team_of(&id).map(|t| {
                Box::new((t.prefix.text(), t.suffix.text(), super::server_state::FORMATS.get(t.color as usize).copied().filter(|c| *c != "reset")))
            });
        }
        e
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    Arbitrary,
    Nearest,
    Furthest,
    Random,
}

#[derive(Debug, Clone)]
struct TypeFilter {
    negated: bool,
    /// Plain type path, or `#tag` path.
    name: String,
}

#[derive(Debug, Clone)]
pub struct Selector {
    player_name: Option<String>,
    uuid: Option<Uuid>,
    current_entity: bool,
    includes_entities: bool,
    max_results: usize,
    order: Order,
    world_limited: bool,
    only_alive: bool,
    players_only: bool,
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
    dx: Option<f64>,
    dy: Option<f64>,
    dz: Option<f64>,
    distance: Option<RangeF>,
    types: Vec<TypeFilter>,
    names: Vec<(bool, String)>,
    gamemodes: Vec<(bool, u8)>,
    level: Option<RangeI>,
    tags: Vec<(bool, String)>,
    /// `nbt=` predicates are kept raw; evaluated by the caller via [`Selector::nbt_filters`].
    nbt: Vec<(bool, String)>,
    /// Name of a team, empty for none at all
    teams: Vec<(bool, String)>,
    scores: Vec<(String, RangeI)>,
    /// An advancement, one of its criteria or all it needs, and whether it is met
    advancements: Vec<(String, Option<String>, bool)>,
    /// Pitch and yaw
    turns: [Option<(f32, f32)>; 2],
    /// Asks for a predicate that no data pack has.
    never: bool,
    pub uses_selector: bool,
}

/// Selector parse error mapped to vanilla translation keys.
pub fn selector_error(key: &str, args: Vec<Text>) -> Text {
    Text::tr(key, args)
}

fn split_options(inner: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut cur = String::new();
    for c in inner.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            '{' | '[' => {
                depth += 1;
                cur.push(c);
            }
            '}' | ']' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth == 0 => {
                if let Some((k, v)) = cur.split_once('=') {
                    out.push((k.trim().to_string(), v.trim().to_string()));
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if let Some((k, v)) = cur.split_once('=') {
        out.push((k.trim().to_string(), v.trim().to_string()));
    }
    out
}

/// What is between the braces of a value.
fn braces(v: &str) -> &str {
    let v = v.trim();
    v.strip_prefix('{').and_then(|v| v.strip_suffix('}')).unwrap_or(v)
}

fn gamemode_from_name(s: &str) -> Option<u8> {
    match s {
        "survival" => Some(0),
        "creative" => Some(1),
        "adventure" => Some(2),
        "spectator" => Some(3),
        _ => None,
    }
}

fn strip_quotes(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\''))) {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

impl Selector {
    pub fn parse(tok: &str) -> Result<Selector, Text> {
        let mut s = Selector {
            player_name: None,
            uuid: None,
            current_entity: false,
            includes_entities: false,
            max_results: 1,
            order: Order::Arbitrary,
            world_limited: false,
            only_alive: false,
            players_only: false,
            x: None,
            y: None,
            z: None,
            dx: None,
            dy: None,
            dz: None,
            distance: None,
            types: Vec::new(),
            names: Vec::new(),
            gamemodes: Vec::new(),
            level: None,
            tags: Vec::new(),
            nbt: Vec::new(),
            teams: Vec::new(),
            scores: Vec::new(),
            advancements: Vec::new(),
            turns: [None; 2],
            never: false,
            uses_selector: false,
        };
        let Some(rest) = tok.strip_prefix('@') else {
            if let Ok(u) = Uuid::parse_str(tok) {
                s.uuid = Some(u);
                s.includes_entities = true;
            } else {
                if tok.is_empty() || tok.len() > 16 {
                    return Err(selector_error("argument.entity.invalid", vec![]));
                }
                s.player_name = Some(tok.to_string());
            }
            return Ok(s);
        };
        s.uses_selector = true;
        let mut chars = rest.chars();
        let kind = chars.next().ok_or_else(|| selector_error("argument.entity.selector.missing", vec![]))?;
        let after = chars.as_str();
        match kind {
            'a' => {
                s.max_results = usize::MAX;
                s.players_only = true;
            }
            'e' => {
                s.max_results = usize::MAX;
                s.includes_entities = true;
                s.only_alive = true;
            }
            'n' => {
                s.max_results = 1;
                s.includes_entities = true;
                s.order = Order::Nearest;
                s.only_alive = true;
            }
            'p' => {
                s.max_results = 1;
                s.order = Order::Nearest;
                s.players_only = true;
            }
            'r' => {
                s.max_results = 1;
                s.order = Order::Random;
                s.players_only = true;
            }
            's' => {
                s.max_results = 1;
                s.includes_entities = true;
                s.current_entity = true;
            }
            c => {
                return Err(selector_error("argument.entity.selector.unknown", vec![Text::lit(format!("@{c}"))]));
            }
        }
        if after.is_empty() {
            return Ok(s);
        }
        let inner = after
            .strip_prefix('[')
            .and_then(|x| x.strip_suffix(']'))
            .ok_or_else(|| selector_error("argument.entity.options.unterminated", vec![]))?;
        for (k, v) in split_options(inner) {
            let (neg, val) = match v.strip_prefix('!') {
                Some(r) => (true, r.to_string()),
                None => (false, v.clone()),
            };
            let bad = || selector_error("argument.entity.options.valueless", vec![Text::lit(k.clone())]);
            match k.as_str() {
                "x" => {
                    s.x = Some(v.parse().map_err(|_| bad())?);
                    s.world_limited = true;
                }
                "y" => {
                    s.y = Some(v.parse().map_err(|_| bad())?);
                    s.world_limited = true;
                }
                "z" => {
                    s.z = Some(v.parse().map_err(|_| bad())?);
                    s.world_limited = true;
                }
                "dx" => {
                    s.dx = Some(v.parse().map_err(|_| bad())?);
                    s.world_limited = true;
                }
                "dy" => {
                    s.dy = Some(v.parse().map_err(|_| bad())?);
                    s.world_limited = true;
                }
                "dz" => {
                    s.dz = Some(v.parse().map_err(|_| bad())?);
                    s.world_limited = true;
                }
                "distance" => {
                    let r = RangeF::parse(&v).ok_or_else(bad)?;
                    if r.min.is_some_and(|m| m < 0.0) {
                        return Err(selector_error("argument.entity.options.distance.negative", vec![]));
                    }
                    s.distance = Some(r);
                    s.world_limited = true;
                }
                "limit" => {
                    let n: i64 = v.parse().map_err(|_| bad())?;
                    if n < 1 {
                        return Err(selector_error("argument.entity.options.limit.toosmall", vec![]));
                    }
                    s.max_results = n as usize;
                }
                "sort" => {
                    s.order = match v.as_str() {
                        "nearest" => Order::Nearest,
                        "furthest" => Order::Furthest,
                        "random" => Order::Random,
                        "arbitrary" => Order::Arbitrary,
                        _ => {
                            return Err(selector_error(
                                "argument.entity.options.sort.irreversible",
                                vec![Text::lit(v.clone())],
                            ));
                        }
                    };
                }
                "type" => {
                    let n = val.strip_prefix("minecraft:").unwrap_or(&val).to_string();
                    let n = match n.strip_prefix("#minecraft:") {
                        Some(t) => format!("#{t}"),
                        None => n,
                    };
                    if !n.starts_with('#') && atomic_data::entity_id_by_name(&n).is_none() && n != "player" {
                        return Err(selector_error(
                            "argument.entity.options.type.invalid",
                            vec![Text::lit(val.clone())],
                        ));
                    }
                    s.types.push(TypeFilter { negated: neg, name: n });
                }
                "name" => s.names.push((neg, strip_quotes(&val))),
                "gamemode" => {
                    let gm = gamemode_from_name(&val).ok_or_else(|| {
                        selector_error("argument.entity.options.mode.invalid", vec![Text::lit(val.clone())])
                    })?;
                    s.gamemodes.push((neg, gm));
                }
                "level" => s.level = Some(RangeI::parse(&v).ok_or_else(bad)?),
                "tag" => s.tags.push((neg, val)),
                "nbt" => s.nbt.push((neg, val)),
                "team" => s.teams.push((neg, val)),
                "scores" => {
                    for (k, v) in split_options(braces(&v)) {
                        s.scores.push((k, RangeI::parse(&v).ok_or_else(bad)?));
                    }
                }
                "advancements" => {
                    // Only players have any.
                    s.includes_entities = false;
                    for (k, v) in split_options(braces(&v)) {
                        let id = k.strip_prefix("minecraft:").unwrap_or(&k).to_string();
                        if v.starts_with('{') {
                            let each = split_options(braces(&v));
                            s.advancements.extend(each.into_iter().map(|(c, yes)| (id.clone(), Some(c), yes == "true")));
                        } else {
                            s.advancements.push((id, None, v == "true"));
                        }
                    }
                }
                "predicate" => s.never = true,
                "x_rotation" | "y_rotation" => {
                    let r = RangeF::parse(&v).ok_or_else(bad)?;
                    let turn = |v: Option<f64>, d: f32| crate::mob::wrap_degrees(v.map_or(d, |v| v as f32));
                    s.turns[(k == "y_rotation") as usize] = Some((turn(r.min, 0.0), turn(r.max, 359.0)));
                }
                other => {
                    return Err(selector_error(
                        "argument.entity.options.unknown",
                        vec![Text::lit(other.to_string())],
                    ));
                }
            }
        }
        Ok(s)
    }

    pub fn is_single(&self) -> bool {
        self.max_results == 1
    }

    pub fn players_only(&self) -> bool {
        self.players_only || (!self.includes_entities && (self.player_name.is_some()))
    }

    /// Raw `nbt=` filters for the caller to evaluate (`(negated, snbt)`).
    pub fn nbt_filters(&self) -> &[(bool, String)] {
        &self.nbt
    }

    fn type_matches(&self, e: &EntityView) -> bool {
        for t in &self.types {
            let hit = if let Some(tag) = t.name.strip_prefix('#') {
                entity_tag_contains(tag, e.type_name)
            } else {
                t.name == e.type_name
            };
            if hit == t.negated {
                return false;
            }
        }
        true
    }

    fn aabb(&self, pos: (f64, f64, f64)) -> Option<[f64; 6]> {
        let b = if self.dx.is_none() && self.dy.is_none() && self.dz.is_none() {
            let d = self.distance.and_then(|r| r.max)?;
            [-d, -d, -d, d + 1.0, d + 1.0, d + 1.0]
        } else {
            let (sx, sy, sz) = (self.dx.unwrap_or(0.0), self.dy.unwrap_or(0.0), self.dz.unwrap_or(0.0));
            [
                sx.min(0.0),
                sy.min(0.0),
                sz.min(0.0),
                sx.max(0.0) + 1.0,
                sy.max(0.0) + 1.0,
                sz.max(0.0) + 1.0,
            ]
        };
        Some([b[0] + pos.0, b[1] + pos.1, b[2] + pos.2, b[3] + pos.0, b[4] + pos.1, b[5] + pos.2])
    }

    /// Resolve against the tenant. `nbt_ok` evaluates an `nbt=` filter for an entity.
    pub fn resolve(
        &self,
        g: &TenantInner,
        src: &Source,
        nbt_ok: &dyn Fn(&EntityView, &str) -> bool,
        rng_seed: u64,
    ) -> Vec<EntityView> {
        let found = self.find(g, src, nbt_ok, rng_seed);
        // Whoever asked may change them, and the next save should know.
        for e in found.iter().filter(|e| e.kind != EntityKind::Player && !e.dim.world.is_first()) {
            let mut selected = g.selected.lock();
            if !selected.contains(&e.dim.world) {
                selected.push(e.dim.world);
            }
        }
        found
    }

    fn find(&self, g: &TenantInner, src: &Source, nbt_ok: &dyn Fn(&EntityView, &str) -> bool, rng_seed: u64) -> Vec<EntityView> {
        if let Some(n) = &self.player_name {
            return g
                .entity_views_of(|_, _, _| false)
                .into_iter()
                .filter(|e| e.kind == EntityKind::Player && e.name.as_deref() == Some(n.as_str()))
                .collect();
        }
        // What is in land that is not loaded is not found, whatever its dimension.
        let mut known: FxHashMap<(Dimension, ChunkPos), bool> = FxHashMap::default();
        let mut here = |eid: i32, dim: Dimension, at: [f64; 2]| {
            Some(eid) == src.entity || {
                let c = ChunkPos::from_block(at[0].floor() as i32, at[1].floor() as i32);
                *known.entry((dim, c)).or_insert_with(|| g.entities_loaded(dim, c))
            }
        };
        if let Some(u) = self.uuid {
            let found = g.entity_view_by_uuid(u);
            return found.filter(|e| e.kind == EntityKind::Player || here(e.eid, e.dim, [e.pos.0, e.pos.2])).into_iter().collect();
        }
        let views = match src.entity {
            _ if !self.current_entity => g.entity_views_of(|eid, dim, at| !self.players_only && (!self.world_limited || dim == src.dim) && here(eid, dim, at)),
            // `@s` is there wherever it is, and there is no need to look at anybody else.
            Some(eid) => g.entity_view(eid).into_iter().collect(),
            None => return Vec::new(),
        };
        let pos = (self.x.unwrap_or(src.pos.0), self.y.unwrap_or(src.pos.1), self.z.unwrap_or(src.pos.2));
        let aabb = self.aabb(pos);
        let pred = |e: &EntityView| -> bool {
            if self.players_only && e.kind != EntityKind::Player {
                return false;
            }
            if self.only_alive && !e.alive {
                return false;
            }
            if self.world_limited && e.dim != src.dim {
                return false;
            }
            if !self.type_matches(e) {
                return false;
            }
            if let Some(b) = aabb {
                let eb = e.bbox();
                let hit = eb[0] < b[3] && eb[3] > b[0] && eb[1] < b[4] && eb[4] > b[1] && eb[2] < b[5] && eb[5] > b[2];
                if !hit {
                    return false;
                }
            }
            if let Some(r) = self.distance {
                if !r.matches_sqr(e.dist_sqr(pos)) {
                    return false;
                }
            }
            for (neg, n) in &self.names {
                let hit = e.name.as_deref() == Some(n.as_str());
                if hit == *neg {
                    return false;
                }
            }
            for (neg, gm) in &self.gamemodes {
                let hit = e.gamemode == Some(*gm);
                if e.gamemode.is_none() || hit == *neg {
                    return false;
                }
            }
            if let Some(l) = self.level {
                if !e.xp_level.is_some_and(|x| l.matches(x as i64)) {
                    return false;
                }
            }
            for (neg, t) in &self.tags {
                let hit = if t.is_empty() { e.tags.is_empty() } else { e.tags.iter().any(|x| x == t) };
                if hit == *neg {
                    return false;
                }
            }
            if self.never {
                return false;
            }
            for (neg, team) in &self.teams {
                let on = g.state.team_of(&super::scoreboard::holder_name(e)).map_or("", |t| t.name.as_str());
                if (on == team) == *neg {
                    return false;
                }
            }
            if !self.scores.is_empty() {
                let who = super::scoreboard::holder_name(e);
                if !self.scores.iter().all(|(o, r)| g.scoreboard.score(&who, o).is_some_and(|s| r.matches(s.value as i64))) {
                    return false;
                }
            }
            if !self.advancements.is_empty() {
                let Some(p) = g.players.get(&e.eid) else { return false };
                if !self.advancements.iter().all(|(a, c, yes)| p.adv.meets(a, c.as_deref()) == Some(*yes)) {
                    return false;
                }
            }
            if self.turns != [None; 2] {
                let (yaw, pitch) = g.rotation(e.eid);
                let within = |r: Option<(f32, f32)>, v: f32| {
                    let v = crate::mob::wrap_degrees(v);
                    r.is_none_or(|(lo, hi)| if lo > hi { v >= lo || v <= hi } else { v >= lo && v <= hi })
                };
                if !within(self.turns[0], pitch) || !within(self.turns[1], yaw) {
                    return false;
                }
            }
            for (neg, snbt) in &self.nbt {
                if nbt_ok(e, snbt) == *neg {
                    return false;
                }
            }
            true
        };
        if self.current_entity {
            return views
                .into_iter()
                .filter(|e| Some(e.eid) == src.entity && pred(e))
                .collect();
        }
        let mut list: Vec<EntityView> = views.into_iter().filter(pred).collect();
        match self.order {
            Order::Arbitrary => {}
            Order::Nearest => list.sort_by(|a, b| a.dist_sqr(pos).total_cmp(&b.dist_sqr(pos))),
            Order::Furthest => list.sort_by(|a, b| b.dist_sqr(pos).total_cmp(&a.dist_sqr(pos))),
            Order::Random => {
                let mut s = rng_seed | 1;
                for i in (1..list.len()).rev() {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    list.swap(i, (s % (i as u64 + 1)) as usize);
                }
            }
        }
        list.truncate(self.max_results);
        list
    }
}

fn entity_tag_contains(tag: &str, type_name: &str) -> bool {
    let Some(eid) = atomic_data::entity_id_by_name(type_name) else {
        return false;
    };
    atomic_data::entity_tag_id_by_name(tag).is_some_and(|t| atomic_data::entity_has_tag(t, eid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_basic_selectors() {
        let s = Selector::parse("@e[type=!player,x=160,y=120,z=0,distance=..28]").unwrap();
        assert!(s.world_limited && s.only_alive && s.types[0].negated);
        assert_eq!(s.distance.unwrap().max, Some(28.0));
        let p = Selector::parse("OracleA").unwrap();
        assert_eq!(p.player_name.as_deref(), Some("OracleA"));
        assert!(Selector::parse("@x").is_err());
    }
}
