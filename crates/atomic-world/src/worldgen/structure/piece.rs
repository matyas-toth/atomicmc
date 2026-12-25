//! `StructurePiece` drawing helpers: piece local coordinates with orientation.

use super::super::feature::cave::{reorient, spawner_nbt};
use super::super::level::{HeightmapKind, rel_dir};
use super::super::random::RandomSource;
use super::super::template::{BoundingBox, Mirror, Rotation};
use super::Placing;
use crate::blocks::is_air;
use crate::vredstone::{Dir, bname, set};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;

/// Default state of a block.
pub fn st(name: &str) -> u16 {
    atomic_data::default_state_by_name(name).unwrap_or_else(|| panic!("unknown block {name}"))
}

/// Builder style property access for block states.
pub trait With {
    fn with(self, key: &str, value: &str) -> u16;
    fn is(self, name: &str) -> bool;
    fn air(self) -> bool;
}

impl With for u16 {
    fn with(self, key: &str, value: &str) -> u16 {
        set(self, key, value)
    }
    fn is(self, name: &str) -> bool {
        bname(self) == name
    }
    fn air(self) -> bool {
        is_air(self)
    }
}

/// `StructurePiece.makeBoundingBox`.
pub fn make_box(x: i32, y: i32, z: i32, d: Dir, w: i32, h: i32, l: i32) -> BoundingBox {
    let (dx, dz) = if d.axis() == 2 { (w, l) } else { (l, w) };
    BoundingBox::new(x, y, z, x + dx - 1, y + h - 1, z + dz - 1)
}

/// `BoundingBox.orientBox`.
#[allow(clippy::too_many_arguments)]
pub fn orient_box(
    x: i32,
    y: i32,
    z: i32,
    ox: i32,
    oy: i32,
    oz: i32,
    w: i32,
    h: i32,
    l: i32,
    d: Dir,
) -> BoundingBox {
    match d {
        Dir::North => BoundingBox::new(
            x + ox,
            y + oy,
            z - l + 1 + oz,
            x + w - 1 + ox,
            y + h - 1 + oy,
            z + oz,
        ),
        Dir::West => BoundingBox::new(
            x - l + 1 + oz,
            y + oy,
            z + ox,
            x + oz,
            y + h - 1 + oy,
            z + w - 1 + ox,
        ),
        Dir::East => BoundingBox::new(
            x + oz,
            y + oy,
            z + ox,
            x + l - 1 + oz,
            y + h - 1 + oy,
            z + w - 1 + ox,
        ),
        _ => BoundingBox::new(
            x + ox,
            y + oy,
            z + oz,
            x + w - 1 + ox,
            y + h - 1 + oy,
            z + l - 1 + oz,
        ),
    }
}

/// `StructurePiece.getWorldPos` for a piece box and orientation.
pub fn world_pos(b: &BoundingBox, ori: Option<Dir>, x: i32, y: i32, z: i32) -> BlockPos {
    let Some(o) = ori else {
        return BlockPos::new(x, y, z);
    };
    let wx = match o {
        Dir::West => b.max.x - z,
        Dir::East => b.min.x + z,
        _ => b.min.x + x,
    };
    let wz = match o {
        Dir::North => b.max.z - z,
        Dir::South => b.min.z + z,
        _ => b.min.z + x,
    };
    BlockPos::new(wx, y + b.min.y, wz)
}

/// Drawing context of one piece in one chunk.
pub struct Draw<'p, 'a> {
    pub p: &'p mut Placing<'a>,
    pub bb: BoundingBox,
    ori: Option<Dir>,
    mirror: Mirror,
    rotation: Rotation,
    /// `canBeReplaced`: blocks this piece may overwrite.
    pub can_replace: fn(u16) -> bool,
}

impl<'p, 'a> Draw<'p, 'a> {
    pub fn new(p: &'p mut Placing<'a>, bb: BoundingBox, ori: Option<Dir>) -> Self {
        // setOrientation
        let (mirror, rotation) = match ori {
            Some(Dir::South) => (Mirror::LeftRight, Rotation::None),
            Some(Dir::West) => (Mirror::LeftRight, Rotation::Cw90),
            Some(Dir::East) => (Mirror::None, Rotation::Cw90),
            _ => (Mirror::None, Rotation::None),
        };
        Draw {
            p,
            bb,
            ori,
            mirror,
            rotation,
            can_replace: |_| true,
        }
    }

    pub fn r(&mut self) -> &mut dyn RandomSource {
        self.p.r
    }

    /// `getWorldPos`.
    pub fn pos(&self, x: i32, y: i32, z: i32) -> BlockPos {
        world_pos(&self.bb, self.ori, x, y, z)
    }

    /// Inside the chunk being decorated.
    pub fn inside(&self, p: BlockPos) -> bool {
        self.p.area.contains(p)
    }

    /// `getBlock`: air outside the chunk.
    pub fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        let q = self.pos(x, y, z);
        if self.inside(q) {
            self.p.l.get_block(q)
        } else {
            0
        }
    }

    /// `placeBlock`.
    pub fn put(&mut self, s: u16, x: i32, y: i32, z: i32) {
        let q = self.pos(x, y, z);
        if !self.inside(q) || !(self.can_replace)(self.get(x, y, z)) {
            return;
        }
        let s = self.rotation.state(self.mirror.state(s));
        self.p.l.set_block(q, s, 2);
        if state_bits::fluid_kind(s) != 0 {
            self.p.l.schedule_fluid(q, s, 0);
        }
        if matches!(
            bname(s),
            "nether_brick_fence"
                | "torch"
                | "wall_torch"
                | "oak_fence"
                | "spruce_fence"
                | "dark_oak_fence"
                | "pale_oak_fence"
                | "acacia_fence"
                | "birch_fence"
                | "jungle_fence"
                | "ladder"
                | "iron_bars"
        ) {
            self.p.l.mark_post_process(q);
        }
    }

    /// `generateBox` with a boundary and an inside block.
    #[allow(clippy::too_many_arguments)]
    pub fn fill(
        &mut self,
        x0: i32,
        y0: i32,
        z0: i32,
        x1: i32,
        y1: i32,
        z1: i32,
        edge: u16,
        inside: u16,
        existing: bool,
    ) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if existing && self.get(x, y, z).air() {
                        continue;
                    }
                    let inner = y != y0 && y != y1 && x != x0 && x != x1 && z != z0 && z != z1;
                    self.put(if inner { inside } else { edge }, x, y, z);
                }
            }
        }
    }

    /// `generateBox` in world coordinates given as a box (pieces without orientation).
    pub fn fill_bb(&mut self, b: &BoundingBox, edge: u16, inside: u16, existing: bool) {
        self.fill(
            b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z, edge, inside, existing,
        );
    }

    /// `generateBox` with a `BlockSelector(random, wall)`.
    #[allow(clippy::too_many_arguments)]
    pub fn select(
        &mut self,
        x0: i32,
        y0: i32,
        z0: i32,
        x1: i32,
        y1: i32,
        z1: i32,
        existing: bool,
        pick: fn(&mut dyn RandomSource, bool) -> u16,
    ) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if existing && self.get(x, y, z).air() {
                        continue;
                    }
                    let wall = y == y0 || y == y1 || x == x0 || x == x1 || z == z0 || z == z1;
                    let s = pick(self.p.r, wall);
                    self.put(s, x, y, z);
                }
            }
        }
    }

    /// `generateAirBox`.
    pub fn air(&mut self, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32) {
        self.fill(x0, y0, z0, x1, y1, z1, 0, 0, false);
    }

    /// `generateMaybeBox`.
    #[allow(clippy::too_many_arguments)]
    pub fn maybe_box(
        &mut self,
        chance: f32,
        x0: i32,
        y0: i32,
        z0: i32,
        x1: i32,
        y1: i32,
        z1: i32,
        edge: u16,
        inside: u16,
        non_air: bool,
        interior: bool,
    ) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if self.p.r.next_f32() > chance
                        || (non_air && self.get(x, y, z).air())
                        || (interior && !self.interior(x, y, z))
                    {
                        continue;
                    }
                    let inner = y != y0 && y != y1 && x != x0 && x != x1 && z != z0 && z != z1;
                    self.put(if inner { inside } else { edge }, x, y, z);
                }
            }
        }
    }

    /// `maybeGenerateBlock`.
    pub fn maybe(&mut self, chance: f32, x: i32, y: i32, z: i32, s: u16) {
        if self.p.r.next_f32() < chance {
            self.put(s, x, y, z);
        }
    }

    /// `generateUpperHalfSphere`.
    #[allow(clippy::too_many_arguments)]
    pub fn half_sphere(
        &mut self,
        x0: i32,
        y0: i32,
        z0: i32,
        x1: i32,
        y1: i32,
        z1: i32,
        s: u16,
        existing: bool,
    ) {
        let (w, h, l) = (
            (x1 - x0 + 1) as f32,
            (y1 - y0 + 1) as f32,
            (z1 - z0 + 1) as f32,
        );
        let (cx, cz) = (x0 as f32 + w / 2.0, z0 as f32 + l / 2.0);
        for y in y0..=y1 {
            let b = (y - y0) as f32 / h;
            for x in x0..=x1 {
                let a = (x as f32 - cx) / (w * 0.5);
                for z in z0..=z1 {
                    let c = (z as f32 - cz) / (l * 0.5);
                    if existing && self.get(x, y, z).air() {
                        continue;
                    }
                    if a * a + b * b + c * c <= 1.05 {
                        self.put(s, x, y, z);
                    }
                }
            }
        }
    }

    /// `isInterior`.
    pub fn interior(&self, x: i32, y: i32, z: i32) -> bool {
        let q = self.pos(x, y + 1, z);
        self.inside(q) && q.y < self.p.l.height(HeightmapKind::OceanFloorWg, q.x, q.z)
    }

    /// `fillColumnDown`.
    pub fn down(&mut self, s: u16, x: i32, y: i32, z: i32) {
        let mut q = self.pos(x, y, z);
        if !self.inside(q) {
            return;
        }
        while replaceable(self.p.l.get_block(q)) && q.y > self.p.l.min_y() + 1 {
            self.p.l.set_block(q, s, 2);
            q.y -= 1;
        }
    }

    /// `createChest`.
    pub fn chest(&mut self, x: i32, y: i32, z: i32, loot: &str) -> bool {
        let q = self.pos(x, y, z);
        self.chest_at(q, loot, None)
    }

    pub fn chest_at(&mut self, q: BlockPos, loot: &str, state: Option<u16>) -> bool {
        if !self.inside(q) || self.p.l.get_block(q).is("chest") {
            return false;
        }
        let s = state.unwrap_or_else(|| reorient(self.p.l, q, st("chest")));
        self.p.l.set_block(q, s, 2);
        self.loot(q, "chest", loot);
        true
    }

    /// `createDispenser`.
    pub fn dispenser(&mut self, x: i32, y: i32, z: i32, facing: Dir, loot: &str) -> bool {
        let q = self.pos(x, y, z);
        if !self.inside(q) || self.p.l.get_block(q).is("dispenser") {
            return false;
        }
        let s = self.rotation.state(
            self.mirror
                .state(st("dispenser").with("facing", facing.name())),
        );
        self.p.l.set_block(q, s, 2);
        self.loot(q, "dispenser", loot);
        true
    }

    /// Mob spawner (`placeCraftSpawner`).
    pub fn spawner(&mut self, x: i32, y: i32, z: i32, mob: &str) {
        let q = self.pos(x, y, z);
        if self.inside(q) {
            self.p.l.set_block(q, st("spawner"), 2);
            self.p
                .l
                .set_block_entity(q, "minecraft:mob_spawner", spawner_nbt(mob));
        }
    }

    /// Attach a chest loot table with a seed from the piece random.
    pub fn loot(&mut self, q: BlockPos, id: &str, loot: &str) {
        let seed = self.p.r.next_i64();
        let nbt = format!("{{LootTable:\"minecraft:chests/{loot}\",LootTableSeed:{seed}L}}");
        self.p
            .l
            .set_block_entity(q, &format!("minecraft:{id}"), nbt);
    }

    /// State as it would be written (orientation applied).
    pub fn oriented(&self, s: u16) -> u16 {
        self.rotation.state(self.mirror.state(s))
    }

    pub fn facing(&self) -> Dir {
        self.ori.unwrap_or(Dir::North)
    }

    /// Block next to a world position.
    pub fn beside(&self, q: BlockPos, d: Dir) -> u16 {
        self.p.l.get_block(rel_dir(q, d))
    }
}

/// `isReplaceableByStructures`.
pub fn replaceable(s: u16) -> bool {
    s.air()
        || matches!(
            bname(s),
            "water" | "lava" | "glow_lichen" | "seagrass" | "tall_seagrass"
        )
}

/// Mob placed with a structure (`setPersistenceRequired`).
pub fn persistent_mob(p: &mut Placing, id: &str, at: [f64; 3], extra: &str) {
    p.l.add_entity(
        &format!("minecraft:{id}"),
        at,
        format!("{{PersistenceRequired:1b{extra}}}"),
    );
}
