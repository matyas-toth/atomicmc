//! Tools and brushes, which belong to an item.

use crate::select::{Kind, add};
use crate::state::{Cx, Pickaxe, both, plural};
use crate::walk;
use crate::words::{Word, direction, number};
use atomic_sdk::edit::{Action, Coordinates, Region, check_mask, check_pattern};
use atomic_sdk::prelude::*;
use atomic_sdk::{Target, fail};

#[derive(Clone, Debug)]
pub enum Tool {
    Select,
    FarSelect,
    Navigate,
    Tree(String),
    Replace(String),
    Cycle,
    Flood { pattern: String, range: f64 },
    FloatingTree,
    Build { left: String, right: String },
    Stack { range: i32, mask: Option<String> },
    Info,
    Brush(Box<Brush>),
}

/// What a brush does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Make {
    Sphere { hollow: bool },
    Cylinder { height: i32, hollow: bool },
    Cube,
    Clipboard { skip_air: bool, entities: bool, biomes: bool, turn: bool },
    CopyPaste { turn: bool },
    Smooth { iterations: u32 },
    Blend,
    Morph { erode: u32, erode_times: u32, fill: u32, fill_times: u32 },
    Raise { by: i32 },
    Gravity,
    Extinguish,
    Butcher { all: bool },
    Splatter { seeds: u32, growth: u32, solid: bool },
    Scatter { count: u32, distance: u32, on_top: bool },
    Shatter { count: u32 },
    Rock { roughness: f64, frequency: f64 },
    Surface,
    Overlay,
    Stencil { image: Option<String>, turn: bool },
    Height { image: Option<String>, height: f64, turn: bool, flatten: bool, steep: bool, smooth: bool },
    Layers { patterns: Vec<String> },
    Forest { kind: String, density: f64 },
    Plant { kind: String },
    Snow { layers: bool },
    Biome { biome: String },
    Deform { formula: String },
    Recursive,
    Splash { density: f64 },
    Command { line: String },
    Line { flat: bool },
    Spline { curve: bool },
    Hang { slack: f64 },
    Sweep { gap: f64 },
    Populate { count: u32, turn: bool },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Brush {
    pub make: Make,
    pub size: f64,
    pub pattern: String,
    #[serde(default)]
    pub mask: Option<String>,
    #[serde(default)]
    pub range: Option<f64>,
}

/// Name, what comes behind it, flags, words for suggestions, and what it does.
type Kinds = &'static [(&'static str, &'static str, &'static str, &'static [Word], &'static str)];

pub const BRUSHES: Kinds = &[
    ("sphere", "<pattern> [radius] [-h]", "h", &[Word::Pattern, Word::Number], "A ball"),
    ("cylinder", "<pattern> [radius] [height] [-h]", "h", &[Word::Pattern, Word::Number, Word::Number], "A cylinder"),
    ("cube", "<pattern> [radius]", "", &[Word::Pattern, Word::Number], "A cube"),
    ("clipboard", "[-a] [-e] [-b] [-r]", "aebr", &[], "Paste the clipboard. -r turns it by chance"),
    ("copypaste", "[radius] [-r]", "r", &[Word::Number], "Sneak to copy what is connected, then paste it"),
    ("smooth", "[radius] [iterations]", "", &[Word::Number, Word::Number], "Even the ground out"),
    ("blendball", "[radius]", "", &[Word::Number], "Every block becomes what is most around it"),
    ("erode", "[radius]", "", &[Word::Number], "Take edges away"),
    ("pull", "[radius]", "", &[Word::Number], "Fill dents"),
    ("morph", "[radius] [erode] [times] [fill] [times]", "", &[Word::Number; 5], "Take away and fill"),
    ("raise", "[radius]", "", &[Word::Number], "Everything one block up"),
    ("lower", "[radius]", "", &[Word::Number], "Everything one block down"),
    ("gravity", "[radius]", "", &[Word::Number], "Everything falls"),
    ("extinguish", "[radius]", "", &[Word::Number], "Put fire out"),
    ("butcher", "[radius] [-f]", "f", &[Word::Number], "Take monsters away, or with -f all mobs"),
    (
        "splatter",
        "<pattern> [radius] [seeds] [growth] [-s]",
        "s",
        &[Word::Pattern, Word::Number, Word::Number, Word::Number],
        "Spots on the surface",
    ),
    (
        "scatter",
        "<pattern> [radius] [count] [distance] [-o]",
        "o",
        &[Word::Pattern, Word::Number, Word::Number, Word::Number],
        "Single blocks on the surface. -o puts them on top",
    ),
    ("shatter", "<pattern> [radius] [count]", "", &[Word::Pattern, Word::Number, Word::Number], "Cracks"),
    (
        "rock",
        "<pattern> [radius] [roughness] [frequency]",
        "",
        &[Word::Pattern, Word::Number, Word::Number, Word::Number],
        "A rock with bumps",
    ),
    ("surface", "<pattern> [radius]", "", &[Word::Pattern, Word::Number], "The connected surface"),
    ("overlay", "<pattern> [radius]", "", &[Word::Pattern, Word::Number], "On top of the ground"),
    ("paint", "<pattern> [radius] [density]", "", &[Word::Pattern, Word::Number, Word::Number], "Some of the blocks"),
    (
        "stencil",
        "<pattern> [radius] [image] [-r]",
        "r",
        &[Word::Pattern, Word::Number, Word::Any],
        "Paint the ground with a picture",
    ),
    (
        "height",
        "[radius] [image] [height] [-r] [-s]",
        "rs",
        &[Word::Number, Word::Any, Word::Number],
        "A hill, or with a negative height a hole",
    ),
    (
        "cliff",
        "[radius] [image] [height] [-r]",
        "r",
        &[Word::Number, Word::Any, Word::Number],
        "A steep plateau at the height you click",
    ),
    (
        "flatten",
        "[radius] [image] [height] [-r] [-s]",
        "rs",
        &[Word::Number, Word::Any, Word::Number],
        "The ground towards the height you click",
    ),
    (
        "layer",
        "<radius> <patterns...>",
        "",
        &[Word::Number, Word::Pattern, Word::Pattern, Word::Pattern, Word::Pattern],
        "The ground in layers from the top",
    ),
    ("forest", "[radius] [density] [kind]", "", &[Word::Number, Word::Number, Word::Feature], "Trees"),
    ("feature", "<kind>", "", &[Word::Feature], "One tree or something else"),
    ("snow", "[radius] [-s]", "s", &[Word::Number], "Let it snow. -s stacks it"),
    ("biome", "<biome> [radius]", "", &[Word::Biome, Word::Number], "Another biome"),
    ("deform", "[radius] <formula>", "", &[Word::Number, Word::Any], "Move blocks with a formula"),
    ("recursive", "<pattern> [radius]", "", &[Word::Pattern, Word::Number], "Connected blocks of the same kind"),
    (
        "line",
        "<pattern> [radius] [-f]",
        "f",
        &[Word::Pattern, Word::Number],
        "From one click to the next. -f goes on from there",
    ),
    (
        "spline",
        "<pattern> [radius]",
        "",
        &[Word::Pattern, Word::Number],
        "Bent through all clicks. Click the last block twice",
    ),
    (
        "polyline",
        "<pattern> [radius]",
        "",
        &[Word::Pattern, Word::Number],
        "Straight through all clicks. Click the last block twice",
    ),
    (
        "catenary",
        "<pattern> [slack] [radius]",
        "",
        &[Word::Pattern, Word::Number, Word::Number],
        "A cable between two clicks",
    ),
    ("sweep", "[gap]", "", &[Word::Number], "The clipboard along a path. Click the last block twice"),
    (
        "populateschematic",
        "[radius] [count] [-r]",
        "r",
        &[Word::Number, Word::Number],
        "The clipboard here and there on the ground",
    ),
    ("command", "[radius] <command>", "", &[Word::Number, Word::Any], "Run a command as you, with {x} {y} {z}"),
];

const ALIASES: [(&str, &str); 22] = [
    ("s", "sphere"),
    ("cyl", "cylinder"),
    ("c", "cylinder"),
    ("copy", "clipboard"),
    ("cp", "copypaste"),
    ("blend", "blendball"),
    ("bb", "blendball"),
    ("grav", "gravity"),
    ("ex", "extinguish"),
    ("kill", "butcher"),
    ("spline3", "spline"),
    ("curve", "spline"),
    ("cat", "catenary"),
    ("sw", "sweep"),
    ("rec", "recursive"),
    ("flat", "flatten"),
    ("popschem", "populateschematic"),
    ("populateschem", "populateschematic"),
    ("cmd", "command"),
    ("tree", "forest"),
    ("set", "cube"),
    ("hill", "height"),
];

pub fn brush_kind(
    name: &str,
) -> Option<&'static (&'static str, &'static str, &'static str, &'static [Word], &'static str)> {
    let name = ALIASES.iter().find(|a| a.0 == name).map_or(name, |a| a.1);
    BRUSHES.iter().find(|b| b.0 == name)
}

/// `cx.args` are those behind the name.
pub fn new_brush(cx: &Cx, name: &str) -> Result<Brush> {
    let a = &cx.args;
    let size = |i, default: f64| cx.check_radius(a.number(i, default)?, cx.we.config.max_brush_radius);
    let mut pattern = String::from("stone");
    if BRUSHES.iter().any(|b| b.0 == name && b.3.first() == Some(&Word::Pattern)) {
        pattern = cx.pattern(0)?;
        check_pattern(&pattern)?;
    }
    let image = |i: usize| {
        a.get(i)
            .filter(|n| !matches!(*n, "none" | "#none"))
            .map(|n| if n.contains('.') { n.into() } else { format!("{n}.png") })
    };
    let times = |i, default: u32, most: u32| Ok::<u32, atomic_sdk::Error>(a.number(i, default)?.min(most));
    let hill = |height: f64, flatten: bool, steep: bool| {
        Ok::<_, atomic_sdk::Error>(Make::Height {
            image: image(1),
            height: a.number(2, height)?,
            turn: a.has('r'),
            flatten,
            steep,
            smooth: a.has('s'),
        })
    };
    let (make, size) = match name {
        "sphere" => (Make::Sphere { hollow: a.has('h') }, size(1, 2.0)?),
        "cylinder" => (Make::Cylinder { height: times(2, 1, 384)? as i32, hollow: a.has('h') }, size(1, 2.0)?),
        "cube" => (Make::Cube, size(1, 2.0)?),
        "clipboard" => {
            let make =
                Make::Clipboard { skip_air: a.has('a'), entities: a.has('e'), biomes: a.has('b'), turn: a.has('r') };
            (make, 0.0)
        }
        "copypaste" => (Make::CopyPaste { turn: a.has('r') }, size(0, 20.0)?),
        "smooth" => (Make::Smooth { iterations: times(1, 4, 100)? }, size(0, 2.0)?),
        "blendball" => (Make::Blend, size(0, 5.0)?),
        "erode" => (Make::Morph { erode: 2, erode_times: 1, fill: 5, fill_times: 1 }, size(0, 5.0)?),
        "pull" => (Make::Morph { erode: 6, erode_times: 0, fill: 2, fill_times: 1 }, size(0, 5.0)?),
        "morph" => {
            let n = |i, d| times(i, d, 10);
            (
                Make::Morph { erode: n(1, 3)?, erode_times: n(2, 1)?, fill: n(3, 3)?, fill_times: n(4, 1)? },
                size(0, 5.0)?,
            )
        }
        "raise" => (Make::Raise { by: 1 }, size(0, 5.0)?),
        "lower" => (Make::Raise { by: -1 }, size(0, 5.0)?),
        "gravity" => (Make::Gravity, size(0, 5.0)?),
        "extinguish" => (Make::Extinguish, size(0, 5.0)?),
        "butcher" => (Make::Butcher { all: a.has('f') }, size(0, 5.0)?),
        "splatter" => (
            Make::Splatter { seeds: times(2, 1, 10_000)?, growth: times(3, 5, 1000)?, solid: a.has('s') },
            size(1, 5.0)?,
        ),
        "scatter" => (
            Make::Scatter { count: times(2, 5, 10_000)?, distance: times(3, 1, 100)?, on_top: a.has('o') },
            size(1, 5.0)?,
        ),
        "shatter" => (Make::Shatter { count: times(2, 10, 1000)? }, size(1, 10.0)?),
        "rock" => (Make::Rock { roughness: a.number(2, 100.0)?, frequency: a.number(3, 25.0)? }, size(1, 10.0)?),
        "surface" => (Make::Surface, size(1, 5.0)?),
        "overlay" => (Make::Overlay, size(1, 5.0)?),
        "paint" => (Make::Splash { density: a.number(2, 20.0)? }, size(1, 5.0)?),
        "stencil" => (Make::Stencil { image: image(2), turn: a.has('r') }, size(1, 5.0)?),
        "height" => (hill(5.0, false, false)?, size(0, 5.0)?),
        "cliff" => (hill(1.0, true, true)?, size(0, 5.0)?),
        "flatten" => (hill(1.0, true, false)?, size(0, 5.0)?),
        "layer" => {
            let patterns = (1..a.words.len()).map(|i| cx.pattern(i)).collect::<Result<Vec<_>>>()?;
            if patterns.is_empty() {
                return fail("Which layers?");
            }
            patterns.iter().try_for_each(|p| check_pattern(p))?;
            (Make::Layers { patterns }, size(0, 5.0)?)
        }
        "forest" => {
            (Make::Forest { density: a.number(1, 5.0)?, kind: a.get(2).unwrap_or("random").into() }, size(0, 5.0)?)
        }
        "feature" => (Make::Plant { kind: a.need(0, "kind")?.into() }, 0.0),
        "snow" => (Make::Snow { layers: a.has('s') }, size(0, 5.0)?),
        "biome" => (Make::Biome { biome: a.need(0, "biome")?.into() }, size(1, 5.0)?),
        "recursive" => (Make::Recursive, size(1, 5.0)?),
        "line" => (Make::Line { flat: !a.has('f') }, size(1, 0.0)?),
        "spline" => (Make::Spline { curve: true }, size(1, 0.0)?),
        "polyline" => (Make::Spline { curve: false }, size(1, 0.0)?),
        "catenary" => (Make::Hang { slack: a.number::<f64>(1, 1.2)?.clamp(1.0, 10.0) }, size(2, 0.0)?),
        "sweep" => (Make::Sweep { gap: a.number::<f64>(0, 1.0)?.clamp(1.0, 1000.0) }, 0.0),
        "populateschematic" => {
            (Make::Populate { count: times(1, 5, 200)?, turn: a.has('r') }, size(0, 10.0)?.min(15.0))
        }
        "deform" | "command" => {
            // The radius may be left out.
            let from = usize::from(a.get(0).is_some_and(|w| w.parse::<f64>().is_ok()) && a.words.len() > 1);
            let text = a.rest(from);
            if text.is_empty() {
                return fail("There is something missing");
            }
            let make = if name == "deform" { Make::Deform { formula: text } } else { Make::Command { line: text } };
            (make, if from == 1 { size(0, 5.0)? } else { 5.0 })
        }
        _ => return fail(format!("There is no brush {name}. /brush lists them")),
    };
    Ok(Brush { make, size, pattern, mask: None, range: None })
}

pub const MONSTERS: &[&str] = &[
    "blaze",
    "bogged",
    "breeze",
    "cave_spider",
    "creaking",
    "creeper",
    "drowned",
    "elder_guardian",
    "ender_dragon",
    "enderman",
    "endermite",
    "evoker",
    "ghast",
    "guardian",
    "hoglin",
    "husk",
    "illusioner",
    "magma_cube",
    "phantom",
    "piglin",
    "piglin_brute",
    "pillager",
    "ravager",
    "shulker",
    "silverfish",
    "skeleton",
    "slime",
    "spider",
    "stray",
    "vex",
    "vindicator",
    "warden",
    "witch",
    "wither",
    "wither_skeleton",
    "zoglin",
    "zombie",
    "zombie_villager",
    "zombified_piglin",
    "giant",
];

/// Everything that is no mob.
const THINGS: &[&str] = &[
    "acacia_boat",
    "acacia_chest_boat",
    "area_effect_cloud",
    "armor_stand",
    "arrow",
    "bamboo_chest_raft",
    "bamboo_raft",
    "birch_boat",
    "birch_chest_boat",
    "block_display",
    "breeze_wind_charge",
    "cherry_boat",
    "cherry_chest_boat",
    "chest_minecart",
    "command_block_minecart",
    "dark_oak_boat",
    "dark_oak_chest_boat",
    "dragon_fireball",
    "egg",
    "end_crystal",
    "ender_pearl",
    "evoker_fangs",
    "experience_bottle",
    "experience_orb",
    "eye_of_ender",
    "falling_block",
    "firework_rocket",
    "fishing_bobber",
    "furnace_minecart",
    "glow_item_frame",
    "hopper_minecart",
    "interaction",
    "item",
    "item_display",
    "item_frame",
    "jungle_boat",
    "jungle_chest_boat",
    "leash_knot",
    "lightning_bolt",
    "lingering_potion",
    "llama_spit",
    "mangrove_boat",
    "mangrove_chest_boat",
    "minecart",
    "oak_boat",
    "oak_chest_boat",
    "ominous_item_spawner",
    "painting",
    "pale_oak_boat",
    "pale_oak_chest_boat",
    "player",
    "potion",
    "shulker_bullet",
    "small_fireball",
    "fireball",
    "snowball",
    "spawner_minecart",
    "spectral_arrow",
    "splash_potion",
    "spruce_boat",
    "spruce_chest_boat",
    "text_display",
    "tnt",
    "tnt_minecart",
    "trident",
    "wind_charge",
    "wither_skull",
];

pub fn mobs() -> Vec<String> {
    server::names(atomic_sdk::Registry::Entity).into_iter().filter(|n| !THINGS.contains(&n.as_str())).collect()
}

fn box_around(at: BlockPos, size: f64) -> Region {
    let r = size as i32;
    Region::cuboid(add(at, [-r; 3]), add(at, [r; 3]))
}

fn chance(n: u32) -> u32 {
    // Good enough to turn things.
    thread_local!(static STATE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
    STATE.with(|s| {
        let mut v = if s.get() == 0 { server::now_ms() | 1 } else { s.get() };
        v ^= v << 13;
        v ^= v >> 7;
        v ^= v << 17;
        s.set(v);
        (v >> 32) as u32 % n.max(1)
    })
}

fn turn(cx: &Cx) -> Result<()> {
    cx.paint(None, Action::Rotate { x: 0, y: chance(4) as i32 * 90, z: 0 }, None)
}

fn paste(at: BlockPos, skip_air: bool, also: Vec<BlockPos>) -> Action {
    Action::Paste { at: Some(at), skip_air, entities: false, biomes: false, only: None, select: false, also }
}

/// A bent path through points, one step after the other.
fn path(points: &[BlockPos], gap: f64) -> Vec<BlockPos> {
    let p = |i: isize| {
        let p = points[i.clamp(0, points.len() as isize - 1) as usize];
        [f64::from(p.x), f64::from(p.y), f64::from(p.z)]
    };
    let mut out = vec![points[0]];
    let mut last = p(0);
    for i in 0..points.len() as isize - 1 {
        let (a, b, c, d) = (p(i - 1), p(i), p(i + 1), p(i + 2));
        for step in 1..=400 {
            let t = f64::from(step) / 400.0;
            let at: [f64; 3] = std::array::from_fn(|k| {
                0.5 * (2.0 * b[k]
                    + (c[k] - a[k]) * t
                    + (2.0 * a[k] - 5.0 * b[k] + 4.0 * c[k] - d[k]) * t * t
                    + (3.0 * b[k] - a[k] - 3.0 * c[k] + d[k]) * t * t * t)
            });
            if (0..3).map(|k| (at[k] - last[k]).powi(2)).sum::<f64>().sqrt() >= gap {
                last = at;
                let [x, y, z] = at.map(|v| v.round() as i32);
                out.push(BlockPos::new(x, y, z));
            }
        }
    }
    out
}

/// A cable that is `slack` times as long as the way.
fn cable(a: BlockPos, b: BlockPos, slack: f64) -> Vec<BlockPos> {
    let way = [b.x - a.x, b.y - a.y, b.z - a.z].map(f64::from);
    let length = way.iter().map(|v| v * v).sum::<f64>().sqrt();
    let sag = length * (3.0 / 8.0 * (slack - 1.0)).sqrt();
    let steps = (length / 4.0).clamp(4.0, 60.0) as i32;
    let at = |i: i32| {
        let t = f64::from(i) / f64::from(steps);
        let [x, y, z] = way.map(|v| v * t);
        add(a, [x, y - 4.0 * sag * t * (1.0 - t), z].map(|v| v.round() as i32))
    };
    (0..=steps).map(at).collect()
}

impl Brush {
    /// Collect clicks until the last one comes twice.
    fn collect(&self, cx: &Cx, at: BlockPos) -> Option<Vec<BlockPos>> {
        cx.with(|u| {
            if u.points.last() == Some(&at) && u.points.len() > 1 {
                return Some(std::mem::take(&mut u.points));
            }
            if u.points.last() != Some(&at) && u.points.len() < 100 {
                u.points.push(at);
            }
            let n = u.points.len() as u64;
            cx.player.action_bar(format!("{}. Click the last one again to finish", plural(n, "point")));
            None
        })
    }

    /// The point before this one.
    fn pair(&self, cx: &Cx, at: BlockPos, go_on: bool) -> Option<BlockPos> {
        cx.with(|u| {
            let first = u.points.pop();
            u.points.clear();
            if first.is_none() || go_on {
                u.points.push(at);
            }
            if first.is_none() {
                cx.player.action_bar("Now click where it goes");
            }
            first
        })
    }

    pub fn stroke(&self, cx: &Cx, at: BlockPos, sneaking: bool) -> Result<()> {
        let (radius, pattern) = (self.size, self.pattern.clone());
        let ball = || Region::sphere(at, radius);
        let r = radius as i32;
        let disc = |low: i32, high: i32| Region::Cylinder {
            center: at,
            radius: [radius; 2],
            min_y: at.y - low,
            max_y: at.y + high,
        };
        let quarter = |turn: bool| if turn { chance(4) } else { 0 };
        let mut mask = self.mask.clone();
        let (region, action) = match &self.make {
            Make::Sphere { hollow } => (Some(if *hollow { ball().shell() } else { ball() }), Action::set(pattern)),
            Make::Cylinder { height, hollow: false } => (Some(disc(0, height - 1)), Action::set(pattern)),
            Make::Cylinder { height, .. } => (Some(disc(0, height - 1)), Action::Walls { pattern }),
            Make::Cube => (Some(box_around(at, radius)), Action::set(pattern)),
            Make::Clipboard { skip_air, entities, biomes, turn: any } => {
                if *any {
                    turn(cx)?;
                }
                let (skip_air, entities, biomes) = (*skip_air, *entities, *biomes);
                (
                    None,
                    Action::Paste {
                        at: Some(at),
                        skip_air,
                        entities,
                        biomes,
                        only: None,
                        select: false,
                        also: Vec::new(),
                    },
                )
            }
            Make::CopyPaste { turn: any } => {
                if sneaking {
                    let find = Action::Find { at, radius, mask: Some("#existing".into()) };
                    cx.paint(None, find, None)?;
                    return cx.edit_then(Some(Region::Found), Action::copy(at), None, |cx, done| {
                        cx.tell(format!("{} copied", plural(done.changed, "block")));
                    });
                }
                if *any {
                    turn(cx)?;
                }
                (None, paste(at, true, Vec::new()))
            }
            Make::Smooth { iterations } => {
                (Some(box_around(at, radius)), Action::Smooth { iterations: *iterations, ground: None })
            }
            Make::Blend => (None, Action::Blend { at, radius }),
            Make::Morph { erode, erode_times, fill, fill_times } => {
                let (erode, erode_times, fill, fill_times) = (*erode, *erode_times, *fill, *fill_times);
                (None, Action::Morph { at, radius, erode, erode_times, fill, fill_times })
            }
            Make::Raise { by } => {
                (Some(ball()), Action::Deform { formula: format!("y=y-({by})"), coordinates: Coordinates::Center })
            }
            Make::Gravity => (Some(box_around(at, radius)), Action::Fall { within: true, leave: None }),
            Make::Extinguish => (Some(ball()), Action::replace("fire,soul_fire", "air")),
            Make::Butcher { all } => {
                let kinds = if *all { mobs() } else { MONSTERS.iter().map(|m| m.to_string()).collect() };
                (Some(ball()), Action::RemoveEntities { kinds, named: false, tamed: false })
            }
            Make::Splatter { seeds, growth, solid } => {
                (None, Action::Splatter { at, radius, pattern, seeds: *seeds, growth: *growth, solid: *solid })
            }
            Make::Scatter { count, distance, on_top } => {
                (None, Action::Scatter { at, radius, pattern, count: *count, distance: *distance, on_top: *on_top })
            }
            Make::Shatter { count } => (None, Action::Shatter { at, radius, pattern, count: *count }),
            Make::Rock { roughness, frequency } => {
                (None, Action::Rock { at, radius: [radius; 3], pattern, roughness: *roughness, frequency: *frequency })
            }
            Make::Surface => (None, Action::Surface { at, radius, pattern }),
            Make::Overlay => (Some(disc(r, r)), Action::Overlay { pattern }),
            Make::Splash { density } => {
                mask = both(mask, Some(format!("%{density}")));
                (Some(ball()), Action::Replace { from: None, to: pattern })
            }
            Make::Stencil { image, turn } => {
                (None, Action::Stencil { at, radius: r as u32, pattern, image: image.clone(), turn: quarter(*turn) })
            }
            Make::Height { image, height, turn, flatten, steep, smooth } => {
                let (image, height, turn) = (image.clone(), *height, quarter(*turn));
                let (flatten, steep, smooth) = (*flatten, *steep, *smooth);
                (None, Action::Height { at, radius: r as u32, height, image, turn, flatten, steep, smooth })
            }
            Make::Layers { patterns } => (None, Action::Layers { at, radius, patterns: patterns.clone() }),
            Make::Forest { kind, density } => {
                (Some(disc(r, r)), Action::Forest { kind: kind.clone(), density: *density })
            }
            Make::Plant { kind } => (None, Action::Plant { at: add(at, [0, 1, 0]), kind: kind.clone() }),
            Make::Snow { layers } => (Some(disc(r, r)), Action::Snow { layers: *layers }),
            Make::Biome { biome } => (Some(disc(r, r)), Action::SetBiome { biome: biome.clone() }),
            Make::Deform { formula } => {
                (Some(ball()), Action::Deform { formula: formula.clone(), coordinates: Coordinates::Unit })
            }
            Make::Recursive => (None, Action::Flood { at, pattern, radius, mask: None }),
            Make::Command { line } => {
                let line = [("{x}", at.x), ("{y}", at.y), ("{z}", at.z), ("{size}", r)]
                    .iter()
                    .fold(line.clone(), |l, (k, v)| l.replace(k, &v.to_string()));
                return crate::commands::run_as(cx, line.trim_start_matches('/'), Some(at));
            }
            Make::Line { flat } => {
                let Some(from) = self.pair(cx, at, !*flat) else { return Ok(()) };
                (None, Action::Line { points: vec![from, at], pattern, radius, hollow: false, curve: false })
            }
            Make::Spline { curve } => {
                let Some(points) = self.collect(cx, at) else { return Ok(()) };
                (None, Action::Line { points, pattern, radius, hollow: false, curve: *curve })
            }
            Make::Hang { slack } => {
                let Some(from) = self.pair(cx, at, false) else { return Ok(()) };
                (None, Action::Line { points: cable(from, at, *slack), pattern, radius, hollow: false, curve: true })
            }
            Make::Sweep { gap } => {
                let Some(points) = self.collect(cx, at) else { return Ok(()) };
                let mut all = path(&points, *gap);
                let first = all.remove(0);
                all.truncate(10_000);
                (None, paste(first, true, all))
            }
            Make::Populate { count, turn: any } => {
                if *any {
                    turn(cx)?;
                }
                let space = cx.space()?;
                let seen = walk::Seen::around(space, at, r, r)?;
                let mut all: Vec<BlockPos> = (0..*count)
                    .filter_map(|_| {
                        let any = || [0, 1].map(|_| chance(2 * r as u32 + 1) as i32 - r);
                        let [x, z] = std::iter::repeat_with(any).find(|[x, z]| x * x + z * z <= r * r)?;
                        seen.ground(at.x + x, at.y + r, at.z + z).map(|p| add(p, [0, 1, 0]))
                    })
                    .collect();
                let Some(first) = all.pop() else { return fail("There is no ground") };
                (None, paste(first, true, all))
            }
        };
        cx.paint(region, action, mask)
    }
}

/// What a click with a tool was about.
#[derive(Clone, Debug)]
pub struct Click {
    pub left: bool,
    /// The block that was hit, if it was near enough.
    pub block: Option<(BlockPos, Block)>,
}

const SIDES: [&str; 6] = ["north", "east", "south", "west", "up", "down"];

/// Values a property may have. Which of them a block knows, the server says.
fn values(property: &str) -> Vec<String> {
    let numbers = |n: i32| (0..n).map(|n| n.to_string()).collect();
    let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect();
    match property {
        "facing" | "vertical_direction" => words(&SIDES),
        "axis" => words(&["x", "y", "z"]),
        "half" => words(&["top", "bottom", "upper", "lower"]),
        "type" => words(&["top", "bottom", "double", "single", "left", "right", "normal", "sticky"]),
        "shape" => words(&[
            "straight",
            "inner_left",
            "inner_right",
            "outer_left",
            "outer_right",
            "north_south",
            "east_west",
            "ascending_east",
            "ascending_west",
            "ascending_north",
            "ascending_south",
            "south_east",
            "south_west",
            "north_west",
            "north_east",
        ]),
        "hinge" => words(&["left", "right"]),
        "face" => words(&["floor", "wall", "ceiling"]),
        "attachment" => words(&["floor", "ceiling", "single_wall", "double_wall"]),
        "part" => words(&["head", "foot"]),
        "mode" => words(&["compare", "subtract", "save", "load", "corner", "data"]),
        "thickness" => words(&["tip_merge", "tip", "frustum", "middle", "base"]),
        "tilt" => words(&["none", "unstable", "partial", "full"]),
        "leaves" => words(&["none", "small", "large"]),
        "orientation" => words(&[
            "down_east",
            "down_north",
            "down_south",
            "down_west",
            "up_east",
            "up_north",
            "up_south",
            "up_west",
            "west_up",
            "east_up",
            "north_up",
            "south_up",
        ]),
        // Walls and redstone have words, everything else is on or off.
        "north" | "east" | "south" | "west" => words(&["true", "false", "none", "low", "tall", "up", "side"]),
        "rotation" => numbers(16),
        "age" | "level" | "power" | "distance" | "layers" | "moisture" | "note" | "bites" | "delay" | "stage"
        | "candles" | "pickles" | "eggs" | "hatch" | "charges" | "honey_level" | "dusted" | "flower_amount"
        | "segment_amount" => numbers(26),
        _ => words(&["true", "false"]),
    }
}

/// The block with the next value of a property.
fn next_value(block: &Block, property: &str) -> Option<String> {
    let now = block.property(property)?;
    let all = values(property);
    let at = all.iter().position(|v| v == now)?;
    let with = |v: &String| block.0.replace(&format!("{property}={now}"), &format!("{property}={v}"));
    all[at + 1..].iter().chain(&all[..at]).map(with).find(|b| check_pattern(b).is_ok())
}

impl Tool {
    pub fn click(&self, cx: &Cx, click: &Click) -> Result<()> {
        let info = cx.info()?;
        let far = |range: f64| -> Result<Target> {
            if let Some((pos, block)) = &click.block {
                // Which side it was, the eyes know.
                let seen = cx.player.looks_at(8.0)?.filter(|t| t.pos == *pos);
                return Ok(seen.unwrap_or(Target { pos: *pos, block: block.clone(), face: [0, 1, 0] }));
            }
            cx.player.looks_at(range)?.map_or_else(|| fail("There is no block in sight"), Ok)
        };
        let range = cx.we.config.range;
        let space = info.position.space();
        // Tools that change one block ask the same way as those that change many.
        let set = |at: BlockPos, pattern: String| cx.paint(Region::cuboid(at, at), Action::set(pattern), None);
        match self {
            Tool::Select | Tool::FarSelect => {
                let at = match (&click.block, self) {
                    (Some((at, _)), _) => *at,
                    (None, Tool::FarSelect) => far(range)?.pos,
                    _ => return Ok(()),
                };
                select(cx, space, at, click.left || info.sneaking)
            }
            Tool::Navigate if click.left => walk::jump_to(cx, cx.we.config.navigation_range),
            Tool::Navigate => walk::through(cx, (cx.we.config.navigation_range - 10.0).max(1.0)),
            Tool::Tree(kind) => {
                let at = add(far(range)?.pos, [0, 1, 0]);
                cx.paint(None, Action::Plant { at, kind: kind.clone() }, None)
            }
            Tool::Replace(pattern) if !click.left && !info.sneaking => set(far(range)?.pos, pattern.clone()),
            Tool::Replace(_) => {
                let block = far(range)?.block;
                cx.tell(format!("The tool sets {} now", block.0));
                let item = held(cx)?;
                cx.with(|u| u.tools.insert(item, Tool::Replace(block.0)));
                Ok(())
            }
            Tool::Cycle => {
                let t = far(range)?;
                let names = || {
                    t.block
                        .0
                        .split_once('[')
                        .map_or("", |b| b.1)
                        .trim_end_matches(']')
                        .split(',')
                        .filter_map(|p| p.split('=').next())
                };
                // Sneaking goes on to the next property, which is kept in the order of clicks.
                let wanted = cx.with(|u| {
                    if click.left || info.sneaking {
                        let n = u.points.first().map_or(0, |p| p.x) + 1;
                        u.points = vec![BlockPos::new(n, 0, 0)];
                    }
                    u.points.first().map_or(0, |p| p.x) as usize
                });
                let all: Vec<&str> = names().filter(|n| !n.is_empty()).collect();
                let Some(name) = all.get(wanted % all.len().max(1)) else {
                    return fail("This block has only one state");
                };
                if click.left || info.sneaking {
                    cx.player.action_bar(format!("Now cycling {name}"));
                    return Ok(());
                }
                let Some(next) = next_value(&t.block, name) else { return fail(format!("{name} has only one value")) };
                cx.player.action_bar(next.clone());
                set(t.pos, next)
            }
            Tool::Flood { pattern, range: radius } => cx.paint(
                None,
                Action::Flood { at: far(range)?.pos, pattern: pattern.clone(), radius: *radius, mask: None },
                None,
            ),
            Tool::FloatingTree => cx.edit(None, Action::FloatingTree { at: far(range)?.pos }),
            Tool::Build { left, right } => {
                let t = far(range)?;
                set(add(t.pos, t.face), if click.left || info.sneaking { left } else { right }.clone())
            }
            Tool::Stack { range: n, mask } => {
                let t = far(range)?;
                let [from, to] = [1, *n].map(|n| add(t.pos, t.face.map(|v| v * n)));
                let mask = both(Some("#air".into()), mask.clone());
                cx.paint(Region::cuboid(from, to), Action::set(t.block.0), mask)
            }
            Tool::Info => {
                let t = far(range)?;
                cx.tell(format!("{} at {} {} {}", t.block.0, t.pos.x, t.pos.y, t.pos.z));
                cx.edit_then(Region::cuboid(t.pos, t.pos).into(), Action::Biomes, None, |cx, done| {
                    cx.tell(format!("The biome is {}", done.names.join(", ")));
                })
            }
            Tool::Brush(b) => b.stroke(cx, far(b.range.unwrap_or(range))?.pos, info.sneaking),
        }
    }
}

/// A click with the wand.
pub fn select(cx: &Cx, space: Space, at: BlockPos, first: bool) -> Result<()> {
    let (told, fuzzy) = cx.with(|u| {
        let s = &mut u.selection;
        if s.space != space {
            *s = crate::select::Selection::new(s.kind, space);
        }
        let told = if first { Ok(s.first(at)) } else { s.second(at) };
        (told, s.kind == Kind::Fuzzy)
    });
    if fuzzy {
        return cx.edit_then(
            None,
            Action::Find { at, radius: cx.we.config.max_radius.min(256.0), mask: None },
            None,
            |cx, done| {
                cx.tell(format!("Selected {} that belong together", plural(done.changed, "block")));
            },
        );
    }
    let mut told = told?;
    let s = cx.with(|u| u.selection.clone());
    if s.kind == Kind::Cuboid {
        let (a, b) = s.corners();
        let n = (b.x - a.x + 1) as u64 * (b.y - a.y + 1) as u64 * (b.z - a.z + 1) as u64;
        told += &format!(" ({})", plural(n, "block"));
    }
    cx.tell(told);
    Ok(())
}

/// Make an item an ordinary one again, also the one that travels without being bound.
pub fn unbind(cx: &Cx, item: &str) {
    let travels = Item::new(item).is(&cx.we.config.navigation_wand);
    cx.with(|u| {
        u.tools.remove(item);
        u.no_navigation |= travels;
    });
}

pub fn held(cx: &Cx) -> Result<String> {
    match cx.player.held_item()? {
        Some(i) => Ok(i.id),
        None => fail("Take an item into your hand first"),
    }
}

/// `/tool <name> ...` with `cx.args` behind the name.
pub fn new_tool(cx: &Cx, name: &str) -> Result<(Tool, String)> {
    let a = &cx.args;
    let checked = |i| cx.pattern(i).and_then(|p| check_pattern(&p).map(|_| p));
    Ok(match name {
        "selwand" => (Tool::Select, "Left and right click select".into()),
        "farwand" => (Tool::FarSelect, "It selects far away blocks".into()),
        "navwand" => (Tool::Navigate, "Left click jumps there, right click goes through walls".into()),
        "tree" => (Tool::Tree(a.get(0).unwrap_or("oak").into()), "It plants trees".into()),
        "repl" => (Tool::Replace(checked(0)?), "Right click replaces a block, left click picks one".into()),
        "cycler" => (Tool::Cycle, "Right click changes a property, left click takes the next one".into()),
        "floodfill" | "flood" => {
            let range = cx.check_radius(a.number(1, 10.0)?, cx.we.config.max_brush_radius)?;
            (Tool::Flood { pattern: checked(0)?, range }, "It fills connected blocks".into())
        }
        "deltree" => (Tool::FloatingTree, "It takes floating trees away".into()),
        "lrbuild" => (Tool::Build { left: checked(0)?, right: checked(1)? }, "Left and right click build".into()),
        "stacker" => {
            if let Some(m) = a.get(1) {
                check_mask(m)?;
            }
            (
                Tool::Stack { range: a.number(0, 10)?.clamp(1, 200), mask: a.get(1).map(String::from) },
                "It stacks blocks".into(),
            )
        }
        "info" => (Tool::Info, "It tells about blocks".into()),
        _ => return fail(format!("There is no tool {name}")),
    })
}

/// A block is about to break by a player with a super pickaxe.
pub fn pickaxe(cx: &Cx, kind: Pickaxe, at: BlockPos, block: &Block) -> Result<()> {
    let name = block.name().to_string();
    match kind {
        Pickaxe::Single => cx.paint(Region::cuboid(at, at), Action::set("air"), None),
        Pickaxe::Area(r) => cx.paint(box_around(at, f64::from(r)), Action::set("air"), Some(name)),
        Pickaxe::Recursive(r) => {
            cx.paint(None, Action::Flood { at, pattern: "air".into(), radius: r, mask: None }, None)
        }
    }
}

/// `/superpickaxe [single|area|recursive] [radius]`
pub fn read_pickaxe(cx: &Cx) -> Result<Option<Pickaxe>> {
    let r = |d: f64| {
        cx.args
            .get(1)
            .map_or(Ok(d), number)
            .and_then(|r| cx.check_radius(r, 5.0f64.max(cx.we.config.max_brush_radius / 5.0)))
    };
    Ok(match cx.args.get(0) {
        None => cx.with(|u| if u.pickaxe.is_some() { None } else { Some(Pickaxe::Single) }),
        Some("off") => None,
        Some("single" | "on") => Some(Pickaxe::Single),
        Some("area") => Some(Pickaxe::Area(r(1.0)? as i32)),
        Some("recursive" | "recur") => Some(Pickaxe::Recursive(r(5.0)?)),
        Some(other) => return fail(format!("There is no pickaxe {other}")),
    })
}

/// For `//stack` and the like: the direction in blocks.
pub fn towards(cx: &Cx, i: usize) -> Result<[i32; 3]> {
    let at = cx.info()?.position;
    direction(cx.args.get(i).unwrap_or("me"), at.yaw, at.pitch, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_have_no_holes() {
        let p = BlockPos::new;
        let all = path(&[p(0, 0, 0), p(10, 5, 0), p(20, 0, 10)], 1.0);
        assert!(all.len() > 20 && all.windows(2).all(|w| (w[0].x - w[1].x).abs() <= 2), "{all:?}");
        let c = cable(p(0, 50, 0), p(40, 50, 0), 1.2);
        assert_eq!((c[0], c[c.len() - 1]), (p(0, 50, 0), p(40, 50, 0)));
        assert!(c.iter().any(|p| p.y < 42), "{c:?}");
    }

    #[test]
    fn every_name_is_there_once() {
        for (short, name) in ALIASES {
            assert!(BRUSHES.iter().all(|b| b.0 != short), "{short}");
            assert!(brush_kind(short).is_some_and(|b| b.0 == name), "{short}");
        }
    }
}
