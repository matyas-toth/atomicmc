//! Which chunks are generated, and in which order.
//!
//! The land is made in squares of 32x32 chunks that go round the middle, so what is near comes first. Within a square
//! it goes row by row: a chunk looks at what lies around it, and the server still knows that from the row before.

use serde::{Deserialize, Serialize};

/// Chunks along the side of a square.
const SIDE: i32 = 32;
/// Chunks the server is asked for at a time. Short enough to stop within a few seconds.
const PART: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Square,
    Circle,
}

/// Everything within so many blocks of a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub shape: Shape,
    pub x: i32,
    pub z: i32,
    pub radius: i32,
}

impl Area {
    /// The first and the last chunk of a row that have at least one block inside.
    fn row(&self, z: i32) -> Option<(i32, i32)> {
        let (from, to) = (i64::from(z) * 16, i64::from(z) * 16 + 15);
        let (middle, radius) = (i64::from(self.z), i64::from(self.radius));
        let away = (from - middle).max(middle - to).max(0);
        if away > radius {
            return None;
        }
        let half = match self.shape {
            Shape::Square => radius,
            Shape::Circle => (radius * radius - away * away).isqrt(),
        };
        let chunk = |x: i64| x.div_euclid(16) as i32;
        Some((chunk(i64::from(self.x) - half), chunk(i64::from(self.x) + half)))
    }

    /// The first and the last row.
    fn rows(&self) -> (i32, i32) {
        ((self.z - self.radius).div_euclid(16), (self.z + self.radius).div_euclid(16))
    }

    /// How many chunks there are.
    pub fn count(&self) -> u64 {
        let (from, to) = self.rows();
        (from..=to).filter_map(|z| self.row(z)).map(|(a, b)| (b - a + 1) as u64).sum()
    }

    fn middle(&self) -> (i32, i32) {
        (self.x.div_euclid(16 * SIDE), self.z.div_euclid(16 * SIDE))
    }

    /// How many squares have to be looked at. Some may have nothing of the area.
    fn squares(&self) -> u64 {
        let (x, z) = self.middle();
        let square = |block: i32| block.div_euclid(16 * SIDE);
        let far = [square(self.x + self.radius) - x, x - square(self.x - self.radius), square(self.z + self.radius) - z, z - square(self.z - self.radius)];
        let rings = far.into_iter().max().unwrap_or(0) as u64;
        (2 * rings + 1).pow(2)
    }

    /// The chunks of a square that are inside.
    fn square(&self, number: u64) -> Vec<(i32, i32)> {
        let (x, z) = spiral(number);
        let (x, z) = ((self.middle().0 + x) * SIDE, (self.middle().1 + z) * SIDE);
        let inside = |z: i32| self.row(z).map(|(a, b)| (a.max(x)..=b.min(x + SIDE - 1)).map(move |x| (x, z)));
        (z..z + SIDE).filter_map(inside).flatten().collect()
    }

    /// The next chunks from a place on, and the place after them. `None` at the end.
    pub fn next(&self, from: Place) -> Option<(Vec<(i32, i32)>, Place)> {
        let mut at = from;
        let squares = self.squares();
        while at.square < squares {
            let all = self.square(at.square);
            let begin = at.part as usize * PART;
            if begin < all.len() {
                let end = (begin + PART).min(all.len());
                let after = if end == all.len() { Place { square: at.square + 1, part: 0 } } else { Place { part: at.part + 1, ..at } };
                return Some((all[begin..end].to_vec(), after));
            }
            at = Place { square: at.square + 1, part: 0 };
        }
        None
    }
}

/// How far somebody has come in an area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    square: u64,
    part: u32,
}

/// The squares around the first one, ring after ring. Each is next to the one before it.
fn spiral(number: u64) -> (i32, i32) {
    if number == 0 {
        return (0, 0);
    }
    // The ring that begins after (2r - 1)² squares.
    let r = (number.isqrt() as i64 + 1) / 2;
    let along = number as i64 - (2 * r - 1).pow(2);
    let (side, step) = (along / (2 * r), along % (2 * r));
    let (x, z) = match side {
        0 => (r, 1 - r + step),
        1 => (r - 1 - step, r),
        2 => (-r, r - 1 - step),
        _ => (1 - r + step, -r),
    };
    (x as i32, z as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_spiral_goes_from_neighbour_to_neighbour() {
        let all: Vec<(i32, i32)> = (0..49).map(spiral).collect();
        assert!(all.windows(2).all(|w| (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs() == 1), "{all:?}");
        let different: HashSet<_> = all.iter().collect();
        assert!(different.len() == 49 && all.iter().all(|(x, z)| x.abs() <= 3 && z.abs() <= 3));
    }

    /// Whether a chunk has a block that is no farther away than the radius.
    fn touches(a: &Area, (x, z): (i32, i32)) -> bool {
        (0..256).any(|i| {
            let (dx, dz) = (i64::from(x * 16 + i % 16 - a.x), i64::from(z * 16 + i / 16 - a.z));
            let r = i64::from(a.radius);
            match a.shape {
                Shape::Square => dx.abs() <= r && dz.abs() <= r,
                Shape::Circle => dx * dx + dz * dz <= r * r,
            }
        })
    }

    #[test]
    fn every_chunk_comes_once() {
        for shape in [Shape::Square, Shape::Circle] {
            for (x, z, radius) in [(0, 0, 0), (0, 0, 500), (-777, 1234, 333), (5, -511, 700)] {
                let area = Area { shape, x, z, radius };
                let (mut at, mut all) = (Place::default(), Vec::new());
                while let Some((some, next)) = area.next(at) {
                    assert!((1..=PART).contains(&some.len()));
                    all.extend(some);
                    at = next;
                }
                let got: HashSet<_> = all.iter().copied().collect();
                assert_eq!((got.len(), all.len() as u64), (all.len(), area.count()), "{area:?}");
                let (cx, cz, far) = (x.div_euclid(16), z.div_euclid(16), radius / 16 + 2);
                let around = (cx - far..=cx + far).flat_map(|x| (cz - far..=cz + far).map(move |z| (x, z)));
                let want: HashSet<_> = around.filter(|c| touches(&area, *c)).collect();
                assert_eq!(got, want, "{area:?}");
            }
        }
    }
}
