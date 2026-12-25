//! Shared pieces of the recursive room generators (strongholds, fortresses, mineshafts).

use super::super::level::Rand;
use super::super::random::RandomSource;
use super::super::template::BoundingBox;
use super::Ctx;
use crate::vredstone::Dir;

/// `PieceWeight`.
#[derive(Debug, Clone, Copy)]
pub struct Weight<K> {
    pub kind: K,
    pub weight: i32,
    /// Maximum number of placements, 0 for no limit.
    max: i32,
    pub placed: i32,
    /// `allowInRow`
    pub row: bool,
}

impl<K: Copy> Weight<K> {
    pub const fn new(kind: K, weight: i32, max: i32) -> Self {
        Weight {
            kind,
            weight,
            max,
            placed: 0,
            row: false,
        }
    }

    pub const fn in_row(self) -> Self {
        Weight {
            kind: self.kind,
            weight: self.weight,
            max: self.max,
            placed: self.placed,
            row: true,
        }
    }

    pub fn valid(&self) -> bool {
        self.max == 0 || self.placed < self.max
    }

    /// Limited and not used up: generation goes on while such a piece remains.
    pub fn limited(&self) -> bool {
        self.max > 0 && self.placed < self.max
    }
}

/// `findCollisionPiece`: index of the first intersecting box.
pub fn collision<'a>(
    boxes: impl Iterator<Item = &'a BoundingBox>,
    b: &BoundingBox,
) -> Option<usize> {
    boxes
        .enumerate()
        .find(|(_, o)| o.intersects(b))
        .map(|e| e.0)
}

type Exit = ((i32, i32, i32), Dir);

/// `generateChildForward`: position and direction of the next piece.
pub fn forward(b: &BoundingBox, d: Dir, side: i32, up: i32) -> Exit {
    let y = b.min.y + up;
    let at = match d {
        Dir::North => (b.min.x + side, y, b.min.z - 1),
        Dir::South => (b.min.x + side, y, b.max.z + 1),
        Dir::West => (b.min.x - 1, y, b.min.z + side),
        _ => (b.max.x + 1, y, b.min.z + side),
    };
    (at, d)
}

/// `generateChildLeft`.
pub fn left(b: &BoundingBox, d: Dir, along: i32, up: i32) -> Exit {
    let y = b.min.y + up;
    if d.axis() == 2 {
        ((b.min.x - 1, y, b.min.z + along), Dir::West)
    } else {
        ((b.min.x + along, y, b.min.z - 1), Dir::North)
    }
}

/// `generateChildRight`.
pub fn right(b: &BoundingBox, d: Dir, along: i32, up: i32) -> Exit {
    let y = b.min.y + up;
    if d.axis() == 2 {
        ((b.max.x + 1, y, b.min.z + along), Dir::East)
    } else {
        ((b.min.x + along, y, b.max.z + 1), Dir::South)
    }
}

/// `moveBelowSeaLevel`: vertical offset for all pieces.
pub fn below_sea_level(all: &BoundingBox, c: &mut Ctx, amount: i32) -> i32 {
    let top = c.sea_level() - amount;
    let mut y = all.span()[1] + c.noise().min_y + 1;
    if y < top {
        y += c.r.next_int(top - y);
    }
    y - all.max.y
}

/// `moveInsideHeights`.
pub fn inside_heights(all: &BoundingBox, r: Rand, lo: i32, hi: i32) -> i32 {
    let n = hi - lo + 1 - all.span()[1];
    let y = if n > 1 { lo + r.next_int(n) } else { lo };
    y - all.min.y
}
