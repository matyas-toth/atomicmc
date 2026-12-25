//! Vanilla argument parsers: world/local coordinates, block positions, numeric ranges.

use atomic_world::Dimension;

/// The executing source (`CommandSourceStack`): entity, level, position and rotation.
#[derive(Debug, Clone, Copy)]
pub struct Source {
    pub entity: Option<i32>,
    pub dim: Dimension,
    pub pos: (f64, f64, f64),
    /// `(yaw, pitch)` in degrees.
    pub rot: (f32, f32),
    /// Eye height of the source entity (for `^` local coordinates anchored at eyes).
    pub eye_height: f64,
    /// `EntityAnchorArgument.Anchor.EYES`
    pub eyes: bool,
}

impl Source {
    /// `withEntity`
    pub fn of(&self, eid: i32, eye_height: f64) -> Source {
        Source { entity: Some(eid), eye_height, ..*self }
    }

    /// `getAnchor().apply`
    pub fn anchor_pos(&self) -> (f64, f64, f64) {
        let up = if self.eyes && self.entity.is_some() { self.eye_height } else { 0.0 };
        (self.pos.0, self.pos.1 + up, self.pos.2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Coord {
    Abs(f64, bool),
    Rel(f64),
    Local(f64),
}

fn parse_coord(tok: &str) -> Option<Coord> {
    if let Some(rest) = tok.strip_prefix('~') {
        let v = if rest.is_empty() { 0.0 } else { rest.parse::<f64>().ok()? };
        Some(Coord::Rel(v))
    } else if let Some(rest) = tok.strip_prefix('^') {
        let v = if rest.is_empty() { 0.0 } else { rest.parse::<f64>().ok()? };
        Some(Coord::Local(v))
    } else {
        let v = tok.parse::<f64>().ok()?;
        Some(Coord::Abs(v, !tok.contains('.')))
    }
}

/// Vanilla `LocalCoordinates.getPosition`.
fn local_to_world(src: &Source, left: f64, up: f64, forwards: f64) -> (f64, f64, f64) {
    use crate::mob::{cos, sin, RAD};
    let (yaw, pitch) = src.rot;
    let (c, s) = (cos((yaw + 90.0) * RAD), sin((yaw + 90.0) * RAD));
    let (c1, s1) = (cos(-pitch * RAD), sin(-pitch * RAD));
    let (c2, s2) = (cos((-pitch + 90.0) * RAD), sin((-pitch + 90.0) * RAD));
    let fwd = ((c * c1) as f64, s1 as f64, (s * c1) as f64);
    let upv = ((c * c2) as f64, s2 as f64, (s * c2) as f64);
    // left = forward x up, negated
    let lx = -(fwd.1 * upv.2 - fwd.2 * upv.1);
    let ly = -(fwd.2 * upv.0 - fwd.0 * upv.2);
    let lz = -(fwd.0 * upv.1 - fwd.1 * upv.0);
    let at = src.anchor_pos();
    (
        at.0 + (fwd.0 * forwards + upv.0 * up + lx * left),
        at.1 + (fwd.1 * forwards + upv.1 * up + ly * left),
        at.2 + (fwd.2 * forwards + upv.2 * up + lz * left),
    )
}

/// Parse a `Vec3Argument` (3 tokens). `center` applies vanilla centre-correction (+0.5 on
/// integer x/z literals), as used by `/tp` and `/summon`.
pub fn parse_vec3(toks: &[&str], src: &Source, center: bool) -> Option<(f64, f64, f64)> {
    if toks.len() < 3 {
        return None;
    }
    let c = [parse_coord(toks[0])?, parse_coord(toks[1])?, parse_coord(toks[2])?];
    let locals = c.iter().filter(|c| matches!(c, Coord::Local(_))).count();
    if locals == 3 {
        let get = |c: Coord| if let Coord::Local(v) = c { v } else { 0.0 };
        return Some(local_to_world(src, get(c[0]), get(c[1]), get(c[2])));
    }
    if locals != 0 {
        return None; // vanilla: argument.pos.mixed
    }
    let base = [src.pos.0, src.pos.1, src.pos.2];
    let mut out = [0.0f64; 3];
    for i in 0..3 {
        out[i] = match c[i] {
            Coord::Abs(v, int_lit) => {
                if center && int_lit && i != 1 {
                    v + 0.5
                } else {
                    v
                }
            }
            Coord::Rel(v) => base[i] + v,
            Coord::Local(_) => unreachable!(),
        };
    }
    Some((out[0], out[1], out[2]))
}

/// Parse a `BlockPosArgument` (3 tokens): integers or relative/local, floored.
pub fn parse_block_pos(toks: &[&str], src: &Source) -> Option<(i32, i32, i32)> {
    if toks.len() < 3 {
        return None;
    }
    for t in &toks[..3] {
        if !(t.starts_with('~') || t.starts_with('^')) && t.contains('.') {
            return None; // absolute block coordinates must be integers
        }
    }
    let (x, y, z) = parse_vec3(toks, src, false)?;
    Some((x.floor() as i32, y.floor() as i32, z.floor() as i32))
}

/// `MinMaxBounds` over doubles (`5`, `..5`, `5..`, `1..5`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RangeF {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl RangeF {
    pub fn parse(s: &str) -> Option<Self> {
        if let Some((a, b)) = s.split_once("..") {
            let min = if a.is_empty() { None } else { Some(a.parse().ok()?) };
            let max = if b.is_empty() { None } else { Some(b.parse().ok()?) };
            if min.is_none() && max.is_none() {
                return None;
            }
            Some(Self { min, max })
        } else {
            let v: f64 = s.parse().ok()?;
            Some(Self { min: Some(v), max: Some(v) })
        }
    }

    pub fn matches(&self, v: f64) -> bool {
        self.min.is_none_or(|m| v >= m) && self.max.is_none_or(|m| v <= m)
    }

    /// Match against a squared value (vanilla `matchesSqr`).
    pub fn matches_sqr(&self, v2: f64) -> bool {
        self.min.is_none_or(|m| v2 >= m * m) && self.max.is_none_or(|m| v2 <= m * m)
    }
}

/// `MinMaxBounds.Ints`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RangeI {
    pub min: Option<i64>,
    pub max: Option<i64>,
}

impl RangeI {
    pub fn parse(s: &str) -> Option<Self> {
        if let Some((a, b)) = s.split_once("..") {
            let min = if a.is_empty() { None } else { Some(a.parse().ok()?) };
            let max = if b.is_empty() { None } else { Some(b.parse().ok()?) };
            if min.is_none() && max.is_none() {
                return None;
            }
            Some(Self { min, max })
        } else {
            let v: i64 = s.parse().ok()?;
            Some(Self { min: Some(v), max: Some(v) })
        }
    }

    pub fn matches(&self, v: i64) -> bool {
        self.min.is_none_or(|m| v >= m) && self.max.is_none_or(|m| v <= m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src() -> Source {
        Source { entity: None, dim: Dimension::Overworld, pos: (10.0, 64.0, -3.0), rot: (0.0, 0.0), eye_height: 1.62, eyes: false }
    }

    #[test]
    fn vec3_center_correction() {
        assert_eq!(parse_vec3(&["1", "2", "3"], &src(), true), Some((1.5, 2.0, 3.5)));
        assert_eq!(parse_vec3(&["1.0", "2", "3.25"], &src(), true), Some((1.0, 2.0, 3.25)));
        assert_eq!(parse_vec3(&["~1", "~", "~-1"], &src(), true), Some((11.0, 64.0, -4.0)));
    }

    #[test]
    fn local_forward_south_at_yaw0() {
        let (x, y, z) = parse_vec3(&["^", "^", "^1"], &src(), false).unwrap();
        assert!((x - 10.0).abs() < 1e-6 && (y - 64.0).abs() < 1e-6 && (z - -2.0).abs() < 1e-6);
    }

    #[test]
    fn ranges() {
        let r = RangeF::parse("..28").unwrap();
        assert!(r.matches(3.0) && !r.matches(29.0));
        assert!(RangeI::parse("3").unwrap().matches(3));
        assert!(RangeF::parse("..").is_none());
    }
}
