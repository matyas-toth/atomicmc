//! Structures made of whole templates: igloos, fossils, ocean ruins, shipwrecks, ruined portals,
//! end cities and buried treasure.

use super::super::biome;
use super::super::data::{f32_of, str_of};
use super::super::feature::config::BlockSet;
use super::super::feature::tree::random_horizontal;
use super::super::level::{HeightmapKind, between, off, up};
use super::super::providers::next_int_inclusive;
use super::super::random::{LegacyRandom, RandomSource, WorldgenRandom};
use super::super::template::{
    BoundingBox, Mirror, Processor, Rotation, Settings, template, transform,
};
use super::piece::{Draw, With, persistent_mob, st};
use super::{Body, Ctx, Piece, Placing, Shape, Stub};
use crate::vredstone::{Dir, rel};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

const ORIGIN: BlockPos = BlockPos { x: 0, y: 0, z: 0 };

/// `onTopOfChunkCenter`.
pub fn on_top<'a>(
    c: &mut Ctx,
    kind: HeightmapKind,
    build: impl FnOnce(&mut Ctx) -> Vec<Piece> + 'a,
) -> Stub<'a> {
    let (x, z) = c.middle();
    let y = c.first_occupied(x, z, kind);
    Some((BlockPos::new(x, y, z), Box::new(build)))
}

/// `getLowestYIn5by5BoxOffset7Blocks`.
pub fn lowest_in_5x5(c: &mut Ctx, r: Rotation) -> BlockPos {
    let (dx, dz) = match r {
        Rotation::None => (5, 5),
        Rotation::Cw90 => (-5, 5),
        Rotation::Cw180 => (-5, -5),
        Rotation::Ccw90 => (5, -5),
    };
    let (x, z) = (c.cx * 16 + 7, c.cz * 16 + 7);
    BlockPos::new(x, c.lowest_y(x, z, dx, dz), z)
}

/// `TemplateStructurePiece.postProcess`; returns the data markers inside the chunk.
pub fn place_template(
    p: &mut Placing,
    name: &str,
    at: BlockPos,
    s: &Settings,
    area: BoundingBox,
) -> Vec<(BlockPos, String)> {
    let t = template(name);
    let mut s = s.clone();
    s.bounds = Some(area);
    if t.place(p.l, at, p.pivot, &s, p.r, 2) {
        t.markers(at, &s)
    } else {
        Vec::new()
    }
}

/// `setCraftLootTable`: only containers get a table (and consume a seed).
pub fn set_loot(p: &mut Placing, q: BlockPos, loot: &str) {
    let s = p.l.get_block(q);
    if s.is("chest") || s.is("trapped_chest") || s.is("barrel") {
        let seed = p.r.next_i64();
        let nbt = format!("{{LootTable:\"minecraft:{loot}\",LootTableSeed:{seed}L}}");
        p.l.set_block_entity(q, &format!("minecraft:{}", crate::vredstone::bname(s)), nbt);
    }
}

/// Processors written like a datapack file.
fn processor(cell: &'static OnceLock<Arc<Processor>>, v: impl FnOnce() -> Value) -> Arc<Processor> {
    cell.get_or_init(|| Arc::new(Processor::parse(Box::leak(Box::new(v())))))
        .clone()
}

fn ignore(air: bool) -> Arc<Processor> {
    static A: OnceLock<Arc<Processor>> = OnceLock::new();
    static B: OnceLock<Arc<Processor>> = OnceLock::new();
    if air {
        A.get_or_init(|| Arc::new(Processor::ignore_structure_and_air()))
            .clone()
    } else {
        B.get_or_init(|| Arc::new(Processor::ignore_structure_blocks()))
            .clone()
    }
}

// --- Buried treasure -------------------------------------------------------------------------

pub struct BuriedTreasure;
struct TreasurePiece;

impl Shape for BuriedTreasure {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        on_top(c, HeightmapKind::OceanFloorWg, |c| {
            let p = BlockPos::new(c.cx * 16 + 9, 90, c.cz * 16 + 9);
            vec![Piece {
                bb: BoundingBox { min: p, max: p },
                body: Box::new(TreasurePiece),
            }]
        })
    }
}

impl Body for TreasurePiece {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        let (x, z) = (bb.min.x, bb.min.z);
        let mut q = BlockPos::new(x, p.l.height(HeightmapKind::OceanFloorWg, x, z), z);
        let liquid = |s: u16| s == st("water") || s == st("lava");
        while q.y > p.l.min_y() {
            let s = p.l.get_block(q);
            let below = p.l.get_block(up(q, -1));
            if ["sandstone", "stone", "andesite", "granite", "diorite"]
                .iter()
                .any(|n| below == st(n))
            {
                let cover = if !s.air() && !liquid(s) {
                    s
                } else {
                    st("sand")
                };
                for d in Dir::ALL {
                    let n = rel(q, d);
                    let a = p.l.get_block(n);
                    if a.air() || liquid(a) {
                        let b = p.l.get_block(up(n, -1));
                        let s = if (b.air() || liquid(b)) && d != Dir::Up {
                            below
                        } else {
                            cover
                        };
                        p.l.set_block(n, s, 3);
                    }
                }
                Draw::new(p, *bb, None).chest_at(q, "buried_treasure", None);
                return;
            }
            q.y -= 1;
        }
    }
}

// --- Igloo -----------------------------------------------------------------------------------

pub struct Igloo;

struct IglooPiece {
    part: usize,
    at: BlockPos,
    rotation: Rotation,
}

/// (template, pivot, offset): top, middle, bottom
const IGLOO: [(&str, BlockPos, BlockPos); 3] = [
    ("igloo/top", BlockPos { x: 3, y: 5, z: 5 }, ORIGIN),
    (
        "igloo/middle",
        BlockPos { x: 1, y: 3, z: 1 },
        BlockPos { x: 2, y: -3, z: 4 },
    ),
    (
        "igloo/bottom",
        BlockPos { x: 3, y: 6, z: 7 },
        BlockPos { x: 0, y: -3, z: -2 },
    ),
];

impl IglooPiece {
    fn settings(&self) -> Settings {
        let mut s = Settings::new(self.rotation, Mirror::None);
        s.pivot = IGLOO[self.part].1;
        s.ignore_waterlogging = true;
        s.processors = vec![ignore(false)];
        s
    }
}

impl Shape for Igloo {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        on_top(c, HeightmapKind::WorldSurfaceWg, |c| {
            let start = BlockPos::new(c.cx * 16, 90, c.cz * 16);
            let rotation = Rotation::random(&mut c.r);
            let mut v = Vec::new();
            let mut add = |part: usize, down: i32| {
                let o = IGLOO[part].2;
                let b = IglooPiece {
                    part,
                    at: off(start, o.x, o.y - down, o.z),
                    rotation,
                };
                let bb = template(IGLOO[part].0).bounding_box(&b.settings(), b.at);
                v.push(Piece {
                    bb,
                    body: Box::new(b),
                });
            };
            if c.r.next_f64() < 0.5 {
                let n = c.r.next_int(8) + 4;
                add(2, n * 3);
                for i in 0..n - 1 {
                    add(1, i * 3);
                }
            }
            add(0, 0);
            v
        })
    }
}

impl Body for IglooPiece {
    fn place(&self, _bb: &BoundingBox, p: &mut Placing) {
        let s = self.settings();
        let o = IGLOO[self.part].2;
        let rel_pos = |q: BlockPos| {
            let t = s.transform(q);
            off(self.at, t.x, t.y, t.z)
        };
        let q = rel_pos(BlockPos::new(3 - o.x, 0, -o.z));
        let h = p.l.height(HeightmapKind::WorldSurfaceWg, q.x, q.z);
        let dy = h - 90 - 1;
        let area = p.area;
        for (m, name) in place_template(p, IGLOO[self.part].0, up(self.at, dy), &s, area) {
            if name == "chest" {
                p.l.set_block(m, 0, 3);
                set_loot(p, up(m, -1), "chests/igloo_chest");
            }
        }
        if self.part == 0 {
            let q = up(rel_pos(BlockPos::new(3, 0, 5)), dy);
            let below = p.l.get_block(up(q, -1));
            if !below.air() && !below.is("ladder") {
                p.l.set_block(q, st("snow_block"), 3);
            }
        }
    }
}

// --- Nether fossil ---------------------------------------------------------------------------

pub struct NetherFossil(pub &'static Value);

struct FossilPiece {
    name: String,
    at: BlockPos,
    rotation: Rotation,
}

impl FossilPiece {
    fn settings(&self) -> Settings {
        let mut s = Settings::new(self.rotation, Mirror::None);
        s.processors = vec![ignore(true)];
        s
    }
}

impl Shape for NetherFossil {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let x = c.cx * 16 + c.r.next_int(16);
        let z = c.cz * 16 + c.r.next_int(16);
        let sea = c.sea_level();
        let n = c.noise();
        let mut y = super::super::providers::HeightP::parse(&self.0["height"], n.min_y, n.height)
            .sample(&mut c.r);
        while y > sea {
            let a = c.column_block(x, y, z);
            y -= 1;
            let b = c.column_block(x, y, z);
            if a.air() && (b.is("soul_sand") || crate::vredstone::face_sturdy(b, Dir::Up)) {
                break;
            }
        }
        if y <= sea {
            return None;
        }
        let at = BlockPos::new(x, y, z);
        Some((
            at,
            Box::new(move |c| {
                let rotation = Rotation::random(&mut c.r);
                let name = format!("nether_fossils/fossil_{}", c.r.next_int(14) + 1);
                let b = FossilPiece { name, at, rotation };
                vec![Piece {
                    bb: template(&b.name).bounding_box(&b.settings(), at),
                    body: Box::new(b),
                }]
            }),
        ))
    }
}

impl Body for FossilPiece {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        let area = p.area.encapsulate(bb);
        place_template(p, &self.name, self.at, &self.settings(), area);
        let c = bb.center();
        let mut r = LegacyRandom::new(p.l.seed())
            .fork_positional()
            .at(c.x, c.y, c.z);
        if r.next_f32() < 0.5 {
            let x = bb.min.x + r.next_int(bb.span()[0]);
            let z = bb.min.z + r.next_int(bb.span()[2]);
            let q = BlockPos::new(x, bb.min.y, z);
            if p.l.get_block(q).air() && area.contains(q) {
                let s = Rotation::random(&mut r).state(st("dried_ghast"));
                p.l.set_block(q, s, 2);
            }
        }
    }
}

// --- Ocean ruins -----------------------------------------------------------------------------

pub struct OceanRuin {
    warm: bool,
    large: f32,
    cluster: f32,
}

struct RuinPiece {
    name: String,
    at: BlockPos,
    rotation: Rotation,
    integrity: f32,
    warm: bool,
    large: bool,
}

impl OceanRuin {
    pub fn parse(v: &'static Value) -> Self {
        OceanRuin {
            warm: str_of(&v["biome_temp"]) == "warm",
            large: f32_of(&v["large_probability"]),
            cluster: f32_of(&v["cluster_probability"]),
        }
    }

    fn add(
        &self,
        c: &mut Ctx,
        v: &mut Vec<Piece>,
        at: BlockPos,
        rotation: Rotation,
        large: bool,
        integrity: f32,
    ) {
        let mut push = |name: String, integrity: f32| {
            let b = RuinPiece {
                name,
                at,
                rotation,
                integrity,
                warm: self.warm,
                large,
            };
            let bb = template(&b.name).bounding_box(&b.settings(), at);
            v.push(Piece {
                bb,
                body: Box::new(b),
            });
        };
        let big = |i: i32| [1, 2, 3, 8][i as usize];
        let big_warm = |i: i32| [4, 5, 6, 7][i as usize];
        if self.warm {
            let name = if large {
                format!("underwater_ruin/big_warm_{}", big_warm(c.r.next_int(4)))
            } else {
                format!("underwater_ruin/warm_{}", c.r.next_int(8) + 1)
            };
            push(name, integrity);
        } else {
            let i = c.r.next_int(if large { 4 } else { 8 });
            let (prefix, i) = if large { ("big_", big(i)) } else { ("", i + 1) };
            push(format!("underwater_ruin/{prefix}brick_{i}"), integrity);
            push(format!("underwater_ruin/{prefix}cracked_{i}"), 0.7);
            push(format!("underwater_ruin/{prefix}mossy_{i}"), 0.5);
        }
    }
}

impl Shape for OceanRuin {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        on_top(c, HeightmapKind::OceanFloorWg, move |c| {
            let at = BlockPos::new(c.cx * 16, 90, c.cz * 16);
            let rotation = Rotation::random(&mut c.r);
            let mut v = Vec::new();
            let large = c.r.next_f32() <= self.large;
            self.add(
                c,
                &mut v,
                at,
                rotation,
                large,
                if large { 0.9 } else { 0.8 },
            );
            if large && c.r.next_f32() <= self.cluster {
                let t = transform(BlockPos::new(15, 0, 15), Mirror::None, rotation, ORIGIN);
                let far = off(at, t.x, 0, t.z);
                let bb = BoundingBox::from_corners(at, far);
                let base = bb.min;
                let r = &mut c.r;
                let mut n = |a: i32, b: i32| next_int_inclusive(r, a, b);
                // allPositions
                let mut list = vec![
                    off(base, -16 + n(1, 8), 0, 16 + n(1, 7)),
                    off(base, -16 + n(1, 8), 0, n(1, 7)),
                    off(base, -16 + n(1, 8), 0, -16 + n(4, 8)),
                    off(base, n(1, 7), 0, 16 + n(1, 7)),
                    off(base, n(1, 7), 0, -16 + n(4, 6)),
                    off(base, 16 + n(1, 7), 0, 16 + n(3, 8)),
                    off(base, 16 + n(1, 7), 0, n(1, 7)),
                    off(base, 16 + n(1, 7), 0, -16 + n(4, 8)),
                ];
                let count = n(4, 8);
                for _ in 0..count {
                    if list.is_empty() {
                        continue;
                    }
                    let i = c.r.next_int(list.len() as i32) as usize;
                    let q = list.remove(i);
                    let rot = Rotation::random(&mut c.r);
                    let t = transform(BlockPos::new(5, 0, 6), Mirror::None, rot, ORIGIN);
                    if !BoundingBox::from_corners(q, off(q, t.x, 0, t.z)).intersects(&bb) {
                        self.add(c, &mut v, q, rot, false, 0.8);
                    }
                }
            }
            v
        })
    }
}

impl RuinPiece {
    fn settings(&self) -> Settings {
        static WARM: OnceLock<Arc<Processor>> = OnceLock::new();
        static COLD: OnceLock<Arc<Processor>> = OnceLock::new();
        let rule = |block: &str, new: &str, loot: &str| {
            json!({"processor_type": "capped", "limit": 5, "delegate": {"processor_type": "rule", "rules": [{
                "input_predicate": {"predicate_type": "block_match", "block": block},
                "location_predicate": {"predicate_type": "always_true"},
                "output_state": {"Name": new},
                "block_entity_modifier": {"type": "append_loot", "loot_table": loot},
            }]}})
        };
        let mut s = Settings::new(self.rotation, Mirror::None);
        s.processors = vec![
            Arc::new(Processor::Rot {
                integrity: self.integrity,
                blocks: None,
            }),
            ignore(true),
            if self.warm {
                processor(&WARM, || {
                    rule("sand", "suspicious_sand", "archaeology/ocean_ruin_warm")
                })
            } else {
                processor(&COLD, || {
                    rule("gravel", "suspicious_gravel", "archaeology/ocean_ruin_cold")
                })
            },
        ];
        s
    }

    /// `OceanRuinPiece.getHeight`.
    fn floor(&self, p: &Placing, at: BlockPos, far: BlockPos) -> i32 {
        let mut lowest = 512;
        let top = at.y - 1;
        let mut deep = 0;
        for q in between(at, far) {
            let mut y = at.y - 1;
            loop {
                let s = p.l.get_block(BlockPos::new(q.x, y, q.z));
                let open =
                    s.air() || state_bits::fluid_kind(s) == 1 || crate::vredstone::tagged(s, "ice");
                if !open || y <= p.l.min_y() + 1 {
                    break;
                }
                y -= 1;
            }
            lowest = lowest.min(y);
            if y < top - 2 {
                deep += 1;
            }
        }
        let w = (at.x - far.x).abs();
        if top - lowest > 2 && deep > w - 2 {
            lowest + 1
        } else {
            at.y
        }
    }
}

impl Body for RuinPiece {
    fn place(&self, _bb: &BoundingBox, p: &mut Placing) {
        let s = self.settings();
        let mut at = self.at;
        at.y = p.l.height(HeightmapKind::OceanFloorWg, at.x, at.z);
        let size = template(&self.name).size;
        let t = transform(
            BlockPos::new(size[0] - 1, 0, size[2] - 1),
            Mirror::None,
            self.rotation,
            ORIGIN,
        );
        at.y = self.floor(p, at, off(at, t.x, t.y, t.z));
        let area = p.area;
        for (m, name) in place_template(p, &self.name, at, &s, area) {
            match name.as_str() {
                "chest" => {
                    let wet = state_bits::fluid_kind(p.l.get_block(m)) == 1;
                    let loot = if self.large {
                        "underwater_ruin_big"
                    } else {
                        "underwater_ruin_small"
                    };
                    let seed = p.r.next_i64();
                    p.l.set_block(
                        m,
                        st("chest").with("waterlogged", if wet { "true" } else { "false" }),
                        2,
                    );
                    let nbt =
                        format!("{{LootTable:\"minecraft:chests/{loot}\",LootTableSeed:{seed}L}}");
                    p.l.set_block_entity(m, "minecraft:chest", nbt);
                }
                "drowned" => {
                    persistent_mob(
                        p,
                        "drowned",
                        [m.x as f64 + 0.5, m.y as f64, m.z as f64 + 0.5],
                        "",
                    );
                    let s = if m.y > p.l.sea_level() {
                        0
                    } else {
                        st("water")
                    };
                    p.l.set_block(m, s, 2);
                }
                _ => {}
            }
        }
    }
}

// --- Shipwreck -------------------------------------------------------------------------------

pub struct Shipwreck {
    pub beached: bool,
}

struct ShipPiece {
    name: String,
    at: BlockPos,
    rotation: Rotation,
    beached: bool,
}

const SHIPS: [&str; 20] = [
    "with_mast",
    "upsidedown_full",
    "upsidedown_fronthalf",
    "upsidedown_backhalf",
    "sideways_full",
    "sideways_fronthalf",
    "sideways_backhalf",
    "rightsideup_full",
    "rightsideup_fronthalf",
    "rightsideup_backhalf",
    "with_mast_degraded",
    "upsidedown_full_degraded",
    "upsidedown_fronthalf_degraded",
    "upsidedown_backhalf_degraded",
    "sideways_full_degraded",
    "sideways_fronthalf_degraded",
    "sideways_backhalf_degraded",
    "rightsideup_full_degraded",
    "rightsideup_fronthalf_degraded",
    "rightsideup_backhalf_degraded",
];
const BEACHED: [&str; 11] = [
    "with_mast",
    "sideways_full",
    "sideways_fronthalf",
    "sideways_backhalf",
    "rightsideup_full",
    "rightsideup_fronthalf",
    "rightsideup_backhalf",
    "with_mast_degraded",
    "rightsideup_full_degraded",
    "rightsideup_fronthalf_degraded",
    "rightsideup_backhalf_degraded",
];

impl ShipPiece {
    fn settings(&self) -> Settings {
        let mut s = Settings::new(self.rotation, Mirror::None);
        s.pivot = BlockPos::new(4, 0, 15);
        s.processors = vec![ignore(true)];
        s
    }

    /// `isTooBigToFitInWorldGenRegion`.
    fn big(&self) -> bool {
        let s = template(&self.name).size;
        s[0] > 32 || s[1] > 32
    }
}

impl Shape for Shipwreck {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let kind = if self.beached {
            HeightmapKind::WorldSurfaceWg
        } else {
            HeightmapKind::OceanFloorWg
        };
        on_top(c, kind, move |c| {
            let rotation = Rotation::random(&mut c.r);
            let list: &[&str] = if self.beached { &BEACHED } else { &SHIPS };
            let name = format!(
                "shipwreck/{}",
                list[c.r.next_int(list.len() as i32) as usize]
            );
            let at = BlockPos::new(c.cx * 16, 90, c.cz * 16);
            let mut b = ShipPiece {
                name,
                at,
                rotation,
                beached: self.beached,
            };
            let t = template(&b.name);
            let bb = t.bounding_box(&b.settings(), at);
            if b.big() {
                let s = bb.span();
                b.at.y = if self.beached {
                    let y = c.lowest_y(bb.min.x, bb.min.z, s[0], s[2]);
                    y - t.size[1] / 2 - c.r.next_int(3)
                } else {
                    c.mean_height(bb.min.x, s[0], bb.min.z, s[2])
                };
            }
            vec![Piece {
                bb,
                body: Box::new(b),
            }]
        })
    }
}

impl Body for ShipPiece {
    fn place(&self, _bb: &BoundingBox, p: &mut Placing) {
        let mut at = self.at;
        let t = template(&self.name);
        if !self.big() {
            let kind = if self.beached {
                HeightmapKind::WorldSurfaceWg
            } else {
                HeightmapKind::OceanFloorWg
            };
            let (mut lowest, mut sum) = (p.l.max_y() + 1, 0);
            for q in between(at, off(at, t.size[0] - 1, 0, t.size[2] - 1)) {
                let h = p.l.height(kind, q.x, q.z);
                sum += h;
                lowest = lowest.min(h);
            }
            at.y = if self.beached {
                lowest - t.size[1] / 2 - p.r.next_int(3)
            } else {
                sum / (t.size[0] * t.size[2]).max(1)
            };
        }
        let area = p.area;
        for (m, name) in place_template(p, &self.name, at, &self.settings(), area) {
            let loot = match name.as_str() {
                "map_chest" => "chests/shipwreck_map",
                "treasure_chest" => "chests/shipwreck_treasure",
                "supply_chest" => "chests/shipwreck_supply",
                _ => continue,
            };
            set_loot(p, up(m, -1), loot);
        }
    }
}

// --- Ruined portal ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vertical {
    OnLand,
    PartlyBuried,
    OnOceanFloor,
    InMountain,
    Underground,
    InNether,
}

struct Setup {
    place: Vertical,
    air_pocket: f32,
    mossiness: f32,
    overgrown: bool,
    vines: bool,
    can_be_cold: bool,
    blackstone: bool,
    weight: f32,
}

pub struct RuinedPortal(Vec<Setup>);

impl RuinedPortal {
    pub fn parse(v: &'static Value) -> Self {
        let b = |v: &Value| v.as_bool().unwrap_or(false);
        RuinedPortal(
            v["setups"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| Setup {
                    place: match str_of(&s["placement"]) {
                        "partly_buried" => Vertical::PartlyBuried,
                        "on_ocean_floor" => Vertical::OnOceanFloor,
                        "in_mountain" => Vertical::InMountain,
                        "underground" => Vertical::Underground,
                        "in_nether" => Vertical::InNether,
                        _ => Vertical::OnLand,
                    },
                    air_pocket: f32_of(&s["air_pocket_probability"]),
                    mossiness: f32_of(&s["mossiness"]),
                    overgrown: b(&s["overgrown"]),
                    vines: b(&s["vines"]),
                    can_be_cold: b(&s["can_be_cold"]),
                    blackstone: b(&s["replace_with_blackstone"]),
                    weight: f32_of(&s["weight"]),
                })
                .collect(),
        )
    }
}

fn portal_map(v: Vertical) -> HeightmapKind {
    if v == Vertical::OnOceanFloor {
        HeightmapKind::OceanFloorWg
    } else {
        HeightmapKind::WorldSurfaceWg
    }
}

struct PortalPiece {
    name: String,
    at: BlockPos,
    place: Vertical,
    cold: bool,
    vines: bool,
    overgrown: bool,
    settings: Settings,
}

impl Shape for RuinedPortal {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let setup = if self.0.len() > 1 {
            let total = self.0.iter().fold(0.0f32, |a, s| a + s.weight);
            let mut f = c.r.next_f32();
            self.0.iter().find(|s| {
                f -= s.weight / total;
                f < 0.0
            })?
        } else {
            &self.0[0]
        };
        let air = setup.air_pocket != 0.0
            && (setup.air_pocket == 1.0 || c.r.next_f32() < setup.air_pocket);
        let name = if c.r.next_f32() < 0.05 {
            format!("ruined_portal/giant_portal_{}", c.r.next_int(3) + 1)
        } else {
            format!("ruined_portal/portal_{}", c.r.next_int(10) + 1)
        };
        let t = template(&name);
        let rotation = Rotation::random(&mut c.r);
        let mirror = if c.r.next_f32() < 0.5 {
            Mirror::None
        } else {
            Mirror::FrontBack
        };
        let mut s = Settings::new(rotation, mirror);
        s.pivot = BlockPos::new(t.size[0] / 2, 0, t.size[2] / 2);
        let origin = BlockPos::new(c.cx * 16, 0, c.cz * 16);
        let bb = t.bounding_box(&s, origin);
        let centre = bb.center();
        let kind = portal_map(setup.place);
        let h = c.first_free(centre.x, centre.z, kind) - 1;
        // findSuitableY
        let floor = c.min_y() + 15;
        let within =
            |r: &mut WorldgenRandom, a: i32, b: i32| if a < b { r.next_between(a, b) } else { b };
        let tall = bb.span()[1];
        let top = match setup.place {
            Vertical::InNether => {
                if air {
                    c.r.next_between(32, 100)
                } else if c.r.next_f32() < 0.5 {
                    c.r.next_between(27, 29)
                } else {
                    c.r.next_between(29, 100)
                }
            }
            Vertical::InMountain => within(&mut c.r, 70, h - tall),
            Vertical::Underground => within(&mut c.r, floor, h - tall),
            Vertical::PartlyBuried => h - tall + c.r.next_between(2, 8),
            _ => h,
        };
        let corners = [
            (bb.min.x, bb.min.z),
            (bb.max.x, bb.min.z),
            (bb.min.x, bb.max.z),
            (bb.max.x, bb.max.z),
        ];
        let mut y = top;
        while y > floor {
            let n = corners
                .iter()
                .filter(|(x, z)| {
                    super::super::proto::is_opaque(kind as usize, c.column_block(*x, y, *z))
                })
                .count();
            if n >= 3 {
                break;
            }
            y -= 1;
        }
        let at = BlockPos::new(origin.x, y, origin.z);
        Some((
            at,
            Box::new(move |c| {
                let cold = setup.can_be_cold
                    && !biome::warm_enough_to_rain(c.biome(at), at, c.sea_level());
                s.processors = portal_processors(setup, air, cold);
                let bb = t.bounding_box(&s, at);
                let b = PortalPiece {
                    name,
                    at,
                    place: setup.place,
                    cold,
                    vines: setup.vines,
                    overgrown: setup.overgrown,
                    settings: s,
                };
                vec![Piece {
                    bb,
                    body: Box::new(b),
                }]
            }),
        ))
    }
}

fn portal_processors(s: &Setup, air: bool, cold: bool) -> Vec<Arc<Processor>> {
    static RULES: [OnceLock<Arc<Processor>>; 4] = [const { OnceLock::new() }; 4];
    static PROTECT: OnceLock<Arc<Processor>> = OnceLock::new();
    let ocean = s.place == Vertical::OnOceanFloor;
    let rules = processor(&RULES[(ocean as usize) << 1 | cold as usize], || {
        let random = |b: &str, p: f32, to: &str| {
            json!({"input_predicate": {"predicate_type": "random_block_match", "block": b, "probability": p},
                   "location_predicate": {"predicate_type": "always_true"}, "output_state": {"Name": to}})
        };
        let always = |b: &str, to: &str| {
            json!({"input_predicate": {"predicate_type": "block_match", "block": b},
                   "location_predicate": {"predicate_type": "always_true"}, "output_state": {"Name": to}})
        };
        let mut rules = vec![random("gold_block", 0.3, "air")];
        rules.push(if ocean {
            always("lava", "magma_block")
        } else if cold {
            always("lava", "netherrack")
        } else {
            random("lava", 0.2, "magma_block")
        });
        if !cold {
            rules.push(random("netherrack", 0.07, "magma_block"));
        }
        json!({"processor_type": "rule", "rules": rules})
    });
    let mut v = vec![
        ignore(!air),
        rules,
        Arc::new(Processor::BlockAge(s.mossiness)),
        processor(
            &PROTECT,
            || json!({"processor_type": "protected_blocks", "value": "#features_cannot_replace"}),
        ),
        Arc::new(Processor::LavaSubmerged),
    ];
    if s.blackstone {
        v.push(Arc::new(Processor::BlackstoneReplace));
    }
    v
}

impl PortalPiece {
    fn rack(&self, p: &mut Placing, q: BlockPos) {
        let s = if !self.cold && p.r.next_f32() < 0.07 {
            "magma_block"
        } else {
            "netherrack"
        };
        p.l.set_block(q, st(s), 3);
    }

    fn drip(&self, p: &mut Placing, mut q: BlockPos) {
        self.rack(p, q);
        let mut n = 8;
        while n > 0 && p.r.next_f32() < 0.5 {
            q.y -= 1;
            n -= 1;
            self.rack(p, q);
        }
    }

    fn leaves(&self, p: &mut Placing, q: BlockPos) {
        if p.r.next_f32() < 0.5
            && p.l.get_block(q).is("netherrack")
            && p.l.get_block(up(q, 1)).air()
        {
            p.l.set_block(up(q, 1), st("jungle_leaves").with("persistent", "true"), 3);
        }
    }
}

impl Body for PortalPiece {
    fn place(&self, bb: &BoundingBox, p: &mut Placing) {
        static KEEP: OnceLock<BlockSet> = OnceLock::new();
        if !p.area.contains(bb.center()) {
            return;
        }
        let area = p.area.encapsulate(bb);
        place_template(p, &self.name, self.at, &self.settings, area);
        // spreadNetherrack
        let surface = matches!(self.place, Vertical::OnLand | Vertical::OnOceanFloor);
        let c = bb.center();
        const CHANCE: [f32; 14] = [
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.9, 0.9, 0.8, 0.7, 0.6, 0.4, 0.2,
        ];
        let s = bb.span();
        let extra = p.r.next_int(1.max(8 - (s[0] + s[2]) / 2 / 2));
        let keep = KEEP.get_or_init(|| BlockSet::tag("features_cannot_replace"));
        for x in c.x - 14..=c.x + 14 {
            for z in c.z - 14..=c.z + 14 {
                let d = 0.max((x - c.x).abs() + (z - c.z).abs() + extra) as usize;
                if d >= 14 || p.r.next_f64() >= CHANCE[d] as f64 {
                    continue;
                }
                let top = p.l.height(portal_map(self.place), x, z) - 1;
                let y = if surface { top } else { bb.min.y.min(top) };
                let q = BlockPos::new(x, y, z);
                if (y - bb.min.y).abs() > 3 {
                    continue;
                }
                let b = p.l.get_block(q);
                let free = b != 0
                    && !b.is("obsidian")
                    && !keep.has(b)
                    && (self.place == Vertical::InNether || !b.is("lava"));
                if free {
                    self.rack(p, q);
                    if self.overgrown {
                        self.leaves(p, q);
                    }
                    self.drip(p, up(q, -1));
                }
            }
        }
        // addNetherrackDripColumnsBelowPortal
        for x in bb.min.x + 1..bb.max.x {
            for z in bb.min.z + 1..bb.max.z {
                let q = BlockPos::new(x, bb.min.y, z);
                if p.l.get_block(q).is("netherrack") {
                    self.drip(p, up(q, -1));
                }
            }
        }
        if self.vines || self.overgrown {
            for q in between(bb.min, bb.max) {
                if self.vines {
                    let s = p.l.get_block(q);
                    if !s.air() && !s.is("vine") {
                        let d = random_horizontal(p.r);
                        let n = rel(q, d);
                        if p.l.get_block(n).air() && crate::shapes::collision_face_full(s, d) {
                            p.l.set_block(n, st("vine").with(d.opposite().name(), "true"), 3);
                        }
                    }
                }
                if self.overgrown {
                    self.leaves(p, q);
                }
            }
        }
    }
}

// --- End city --------------------------------------------------------------------------------

pub struct EndCity;

struct CityPiece {
    name: &'static str,
    at: BlockPos,
    rotation: Rotation,
    /// Templates that carve out their air blocks.
    overwrite: bool,
}

struct CityPart {
    piece: CityPiece,
    bb: BoundingBox,
    depth: i32,
}

impl CityPiece {
    fn settings(&self) -> Settings {
        let mut s = Settings::new(self.rotation, Mirror::None);
        s.ignore_entities = true;
        s.processors = vec![ignore(!self.overwrite)];
        s
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    House,
    Tower,
    Bridge,
    FatTower,
}

struct City<'c, 'g> {
    c: &'c mut Ctx<'g>,
    ship: bool,
}

fn city_part(name: &'static str, at: BlockPos, rotation: Rotation, overwrite: bool) -> CityPart {
    let piece = CityPiece {
        name,
        at,
        rotation,
        overwrite,
    };
    let bb = template(&format!("end_city/{name}")).bounding_box(&piece.settings(), at);
    CityPart {
        piece,
        bb,
        depth: 0,
    }
}

/// Position, rotation and generation depth of the piece children attach to.
#[derive(Clone, Copy)]
struct Anchor {
    at: BlockPos,
    rotation: Rotation,
    depth: i32,
}

impl CityPart {
    fn anchor(&self) -> Anchor {
        Anchor {
            at: self.piece.at,
            rotation: self.piece.rotation,
            depth: self.depth,
        }
    }
}

type Parts = Vec<CityPart>;

/// `addHelper(pieces, addPiece(parent, start, name, rotation, overwrite))`.
fn add(
    v: &mut Parts,
    a: Anchor,
    d: (i32, i32, i32),
    name: &'static str,
    rotation: Rotation,
    overwrite: bool,
) -> Anchor {
    let t = transform(
        BlockPos::new(d.0, d.1, d.2),
        Mirror::None,
        a.rotation,
        ORIGIN,
    );
    let p = city_part(name, off(a.at, t.x, t.y, t.z), rotation, overwrite);
    let n = p.anchor();
    v.push(p);
    n
}

impl City<'_, '_> {
    /// `recursiveChildren`.
    fn children(
        &mut self,
        s: Section,
        counter: i32,
        a: Anchor,
        start: (i32, i32, i32),
        out: &mut Parts,
    ) -> bool {
        if counter > 8 {
            return false;
        }
        let mut list = Vec::new();
        if !self.generate(s, counter, a, start, &mut list) {
            return false;
        }
        let depth = self.c.r.next_i32();
        for p in list.iter_mut() {
            p.depth = depth;
            if out
                .iter()
                .find(|o| o.bb.intersects(&p.bb))
                .is_some_and(|o| o.depth != a.depth)
            {
                return false;
            }
        }
        out.append(&mut list);
        true
    }

    fn generate(
        &mut self,
        s: Section,
        counter: i32,
        a: Anchor,
        start: (i32, i32, i32),
        v: &mut Parts,
    ) -> bool {
        let rot = a.rotation;
        match s {
            Section::House => {
                let mut p = add(v, a, start, "base_floor", rot, true);
                match self.c.r.next_int(3) {
                    0 => {
                        add(v, p, (-1, 4, -1), "base_roof", rot, true);
                    }
                    1 => {
                        p = add(v, p, (-1, 0, -1), "second_floor_2", rot, false);
                        p = add(v, p, (-1, 8, -1), "second_roof", rot, false);
                        self.children(Section::Tower, counter + 1, p, (0, 0, 0), v);
                    }
                    _ => {
                        p = add(v, p, (-1, 0, -1), "second_floor_2", rot, false);
                        p = add(v, p, (-1, 4, -1), "third_floor_2", rot, false);
                        p = add(v, p, (-1, 8, -1), "third_roof", rot, true);
                        self.children(Section::Tower, counter + 1, p, (0, 0, 0), v);
                    }
                }
                true
            }
            Section::Tower => {
                let d = (3 + self.c.r.next_int(2), -3, 3 + self.c.r.next_int(2));
                let mut p = add(v, a, d, "tower_base", rot, true);
                p = add(v, p, (0, 7, 0), "tower_piece", rot, true);
                let mut mark = (self.c.r.next_int(3) == 0).then_some(p);
                let n = 1 + self.c.r.next_int(3);
                for i in 0..n {
                    p = add(v, p, (0, 4, 0), "tower_piece", rot, true);
                    if i < n - 1 && self.c.r.next_bool() {
                        mark = Some(p);
                    }
                }
                if let Some(m) = mark {
                    const BRIDGES: [(Rotation, (i32, i32, i32)); 4] = [
                        (Rotation::None, (1, -1, 0)),
                        (Rotation::Cw90, (6, -1, 1)),
                        (Rotation::Ccw90, (0, -1, 5)),
                        (Rotation::Cw180, (5, -1, 6)),
                    ];
                    for (r, d) in BRIDGES {
                        if self.c.r.next_bool() {
                            let b = add(v, m, d, "bridge_end", rot.then(r), true);
                            self.children(Section::Bridge, counter + 1, b, (0, 0, 0), v);
                        }
                    }
                } else if counter != 7 {
                    return self.children(Section::FatTower, counter + 1, p, (0, 0, 0), v);
                }
                add(v, p, (-1, 4, -1), "tower_top", rot, true);
                true
            }
            Section::Bridge => {
                let n = self.c.r.next_int(4) + 1;
                let mut p = add(v, a, (0, 0, -4), "bridge_piece", rot, true);
                v.last_mut().unwrap().depth = -1;
                p.depth = -1;
                let mut y = 0;
                for _ in 0..n {
                    if self.c.r.next_bool() {
                        p = add(v, p, (0, y, -4), "bridge_piece", rot, true);
                        y = 0;
                    } else {
                        if self.c.r.next_bool() {
                            p = add(v, p, (0, y, -4), "bridge_steep_stairs", rot, true);
                        } else {
                            p = add(v, p, (0, y, -8), "bridge_gentle_stairs", rot, true);
                        }
                        y = 4;
                    }
                }
                if !self.ship && self.c.r.next_int(10 - counter) == 0 {
                    let d = (-8 + self.c.r.next_int(8), y, -70 + self.c.r.next_int(10));
                    add(v, p, d, "ship", rot, true);
                    self.ship = true;
                } else if !self.children(Section::House, counter + 1, p, (-3, y + 1, -11), v) {
                    return false;
                }
                add(
                    v,
                    p,
                    (4, y, 0),
                    "bridge_end",
                    rot.then(Rotation::Cw180),
                    true,
                );
                v.last_mut().unwrap().depth = -1;
                true
            }
            Section::FatTower => {
                let mut p = add(v, a, (-3, 4, -3), "fat_tower_base", rot, true);
                p = add(v, p, (0, 4, 0), "fat_tower_middle", rot, true);
                for _ in 0..2 {
                    if self.c.r.next_int(3) == 0 {
                        break;
                    }
                    p = add(v, p, (0, 8, 0), "fat_tower_middle", rot, true);
                    const BRIDGES: [(Rotation, (i32, i32, i32)); 4] = [
                        (Rotation::None, (4, -1, 0)),
                        (Rotation::Cw90, (12, -1, 4)),
                        (Rotation::Ccw90, (0, -1, 8)),
                        (Rotation::Cw180, (8, -1, 12)),
                    ];
                    for (r, d) in BRIDGES {
                        if self.c.r.next_bool() {
                            let b = add(v, p, d, "bridge_end", rot.then(r), true);
                            self.children(Section::Bridge, counter + 1, b, (0, 0, 0), v);
                        }
                    }
                }
                add(v, p, (-2, 8, -2), "fat_tower_top", rot, true);
                true
            }
        }
    }
}

impl Shape for EndCity {
    fn find<'a>(&'a self, c: &mut Ctx) -> Stub<'a> {
        let rot = Rotation::random(&mut c.r);
        let at = lowest_in_5x5(c, rot);
        if at.y < 60 {
            return None;
        }
        Some((
            at,
            Box::new(move |c| {
                let first = city_part("base_floor", at, rot, true);
                let mut p = first.anchor();
                let mut v = vec![first];
                p = add(&mut v, p, (-1, 0, -1), "second_floor_1", rot, false);
                p = add(&mut v, p, (-1, 4, -1), "third_floor_1", rot, false);
                p = add(&mut v, p, (-1, 8, -1), "third_roof", rot, true);
                City { c, ship: false }.children(Section::Tower, 1, p, (0, 0, 0), &mut v);
                v.into_iter()
                    .map(|p| Piece {
                        bb: p.bb,
                        body: Box::new(p.piece) as Box<dyn Body>,
                    })
                    .collect()
            }),
        ))
    }
}

impl Body for CityPiece {
    fn place(&self, _bb: &BoundingBox, p: &mut Placing) {
        let area = p.area;
        for (m, name) in place_template(
            p,
            &format!("end_city/{}", self.name),
            self.at,
            &self.settings(),
            area,
        ) {
            let at = [m.x as f64 + 0.5, m.y as f64, m.z as f64 + 0.5];
            if name.starts_with("Chest") {
                if area.contains(up(m, -1)) {
                    set_loot(p, up(m, -1), "chests/end_city_treasure");
                }
            } else if name.starts_with("Sentry") {
                p.l.add_entity("minecraft:shulker", at, "{}".into());
            } else if name.starts_with("Elytra") {
                let f = self.rotation.dir(Dir::South);
                p.l.add_entity(
                    "minecraft:item_frame",
                    at,
                    format!(
                        "{{Facing:{}b,Item:{{id:\"minecraft:elytra\",count:1}}}}",
                        f as u8
                    ),
                );
            }
        }
    }
}
