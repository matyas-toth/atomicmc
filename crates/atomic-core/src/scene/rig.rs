//! Models of plugins whose parts move.
//!
//! Every part is a display at the same place, and where it is in the model is its transformation. So a model walks with
//! one short packet for each part, and clients make all the steps in between. The packets of a motion are made once, when
//! the model is: after that, a picture of it is the same bytes for everybody who looks.

use super::config::{BILLBOARDS, Common};
use super::show::{self, Ids, Panel, Thing};
use crate::plugins::values;
use crate::tenant::TenantRuntime;
use crate::worlds::config::Spot;
use atomic_plugin_api::{Billboard, Motion, Rig, RigPose, RigShows};
use atomic_protocol::types::PacketWriter;
use atomic_world::World;
use bytes::Bytes;
use std::collections::BTreeMap;
use std::sync::Arc;

pub const PARTS: usize = 64;
const FRAMES: usize = 1024;
/// Packets a motion can have, with the steps of [`moments`].
const PICTURES: usize = PARTS * FRAMES;
/// Clients turn the short way from one picture to the next, so a longer turn needs steps in between. Each of them goes
/// this far at most.
const STEP: f32 = 90.0;
/// How long a part takes to come back from a motion, in ticks.
const BACK: i32 = 5;
const BYTE: u8 = 0;
const INT: u8 = 1;
const FLOAT: u8 = 3;
const COMPONENT: u8 = 5;
const ITEM: u8 = 7;
const BLOCK: u8 = 14;
const VECTOR3: u8 = 33;
const QUATERNION: u8 = 34;

/// A rig where it stands.
#[derive(Clone)]
pub struct Placed {
    pub rig: Rig,
    pub at: Spot,
    pub dim: atomic_world::DimensionKind,
}

type Vec3 = [f32; 3];
type Quat = [f32; 4];

fn times(a: Quat, b: Quat) -> Quat {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

fn turned(q: Quat, v: Vec3) -> Vec3 {
    let [x, y, z, _] = times(times(q, [v[0], v[1], v[2], 0.0]), [-q[0], -q[1], -q[2], q[3]]);
    [x, y, z]
}

/// Around z first, then x, then y.
fn rotation(turn: Vec3) -> Quat {
    let half = |i: usize| (turn[i].to_radians() / 2.0).sin_cos();
    let ((sx, cx), (sy, cy), (sz, cz)) = (half(0), half(1), half(2));
    times(times([0.0, sy, 0.0, cy], [sx, 0.0, 0.0, cx]), [0.0, 0.0, sz, cz])
}

/// Where something is, with everything it goes along with.
#[derive(Clone, Copy, PartialEq)]
struct Whole {
    at: Vec3,
    turn: Quat,
    scale: Vec3,
}

impl Whole {
    fn then(self, p: &RigPose, more: &RigPose) -> Self {
        let at = [0, 1, 2].map(|i| (p.at[i] + more.at[i]) * self.scale[i]);
        let at = turned(self.turn, at);
        let turn = [0, 1, 2].map(|i| p.turn[i] + more.turn[i]);
        Self {
            at: [0, 1, 2].map(|i| self.at[i] + at[i]),
            turn: times(self.turn, rotation(turn)),
            scale: [0, 1, 2].map(|i| self.scale[i] * p.scale[i] * more.scale[i]),
        }
    }
}

fn entry(w: &mut PacketWriter, i: u8, kind: u8, f: impl FnOnce(&mut PacketWriter)) {
    w.write_u8(i);
    w.write_varint(i32::from(kind));
    f(w);
}

fn write_whole(w: &mut PacketWriter, t: &Whole, block: bool) {
    // The corner of a block is where it is, and the middle of everything else.
    let at = if block {
        let off = turned(t.turn, t.scale.map(|s| -0.5 * s));
        [0, 1, 2].map(|i| t.at[i] + off[i])
    } else {
        t.at
    };
    entry(w, 11, VECTOR3, |w| at.iter().for_each(|v| w.write_f32(*v)));
    entry(w, 12, VECTOR3, |w| t.scale.iter().for_each(|v| w.write_f32(*v)));
    entry(w, 13, QUATERNION, |w| t.turn.iter().for_each(|v| w.write_f32(*v)));
}

/// The pose of a part at a moment of a motion, between the frames it has.
fn sample(frames: &[(u32, RigPose)], tick: u32) -> RigPose {
    let Some(next) = frames.iter().position(|f| f.0 >= tick) else {
        return frames.last().map_or_else(RigPose::default, |f| f.1);
    };
    if next == 0 {
        return frames[0].1;
    }
    let ((t0, a), (t1, b)) = (frames[next - 1], frames[next]);
    let part = (tick - t0) as f32 / (t1 - t0) as f32;
    let mix = |a: Vec3, b: Vec3| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * part);
    RigPose { at: mix(a.at, b.at), turn: mix(a.turn, b.turn), scale: mix(a.scale, b.scale) }
}

/// What clients are told when a motion comes to a tick: where the parts go until a later one.
struct Picture {
    tick: u32,
    packet: Bytes,
}

pub struct Reel {
    ticks: u32,
    repeat: bool,
    pictures: Vec<Picture>,
    /// The parts it moves, by their place in the rig.
    parts: Vec<usize>,
}

/// The motions of a model, and the one it is in.
pub struct Moves {
    reels: Arc<BTreeMap<String, Reel>>,
    /// For each part, the packet that brings it back to its usual pose.
    backs: Arc<Vec<Option<Bytes>>>,
    idle: Option<String>,
    now: Option<String>,
    begun: u64,
    /// The one whose parts are not in their usual pose.
    seen: Option<String>,
}

impl Moves {
    /// Begin a motion, or go back to the usual one. `false` if there is none of this name.
    pub fn play(&mut self, motion: Option<String>, tick: u64) -> bool {
        if motion.as_ref().is_some_and(|m| !self.reels.contains_key(m)) {
            return false;
        }
        (self.now, self.begun) = (motion, tick);
        true
    }

    /// What is due in this tick.
    pub fn due(&mut self, tick: u64, out: &mut Vec<Bytes>) {
        let over = |m: &String, begun: u64| {
            self.reels.get(m).is_none_or(|r| !r.repeat && tick.saturating_sub(begun) >= u64::from(r.ticks))
        };
        if self.now.as_ref().is_some_and(|m| over(m, self.begun)) {
            (self.now, self.begun) = (None, tick);
        }
        let plays = self.now.as_ref().or(self.idle.as_ref()).filter(|m| !over(m, self.begun));
        let reel = plays.and_then(|m| self.reels.get(m));
        if plays != self.seen.as_ref() {
            // What the last one moved and this one does not would stay where it is. Somebody who comes now sees it in
            // its usual pose, and so should everybody.
            let moved = self.seen.as_ref().and_then(|m| self.reels.get(m)).map_or(&[][..], |r| &r.parts);
            let left = moved.iter().filter(|i| reel.is_none_or(|r| !r.parts.contains(i)));
            out.extend(left.filter_map(|i| self.backs.get(*i)?.clone()));
            self.seen = plays.cloned();
        }
        if let Some(reel) = reel {
            let at = (tick.saturating_sub(self.begun) % u64::from(reel.ticks)) as u32;
            out.extend(reel.pictures.iter().filter(|p| p.tick == at).map(|p| p.packet.clone()));
        }
    }
}

/// Whether all of it makes sense.
pub fn check(rig: &Rig) -> Result<(), String> {
    if rig.parts.is_empty() || rig.parts.len() > PARTS {
        return Err(format!("A rig has 1 to {PARTS} parts"));
    }
    if !(rig.scale.is_finite() && rig.scale > 0.0 && rig.scale <= 64.0) {
        return Err("The scale of a rig goes up to 64".into());
    }
    if !(rig.view_distance.is_finite() && (1.0..=512.0).contains(&rig.view_distance)) {
        return Err("The view distance of a rig goes from 1 to 512".into());
    }
    let sound = |p: &RigPose| p.at.iter().chain(&p.turn).chain(&p.scale).all(|v| v.is_finite() && v.abs() < 10_000.0);
    for (i, p) in rig.parts.iter().enumerate() {
        if rig.parts[..i].iter().any(|o| o.name == p.name) {
            return Err(format!("There are two parts with the name {:?}", p.name));
        }
        if p.parent.as_ref().is_some_and(|parent| !rig.parts[..i].iter().any(|o| o.name == *parent)) {
            return Err(format!("The parent of {:?} has to come before it", p.name));
        }
        if !sound(&p.pose) {
            return Err(format!("The pose of {:?} is out of bounds", p.name));
        }
        match &p.shows {
            RigShows::Item(item) => drop(values::stack(item).map_err(|e| e.message)?),
            RigShows::Block(block) => drop(values::state(block).map_err(|e| e.message)?),
            RigShows::Text(_) | RigShows::Nothing => {}
        }
    }
    for (name, m) in &rig.motions {
        if m.ticks == 0 || m.ticks > 72_000 || m.frames.len() > FRAMES {
            return Err(format!("The motion {name:?} has to take 1 to 72000 ticks and have at most {FRAMES} frames"));
        }
        for f in &m.frames {
            if f.tick > m.ticks || !sound(&f.pose) || !rig.parts.iter().any(|p| p.name == f.part) {
                return Err(format!(
                    "A frame of {name:?} is after its end, out of bounds, or about a part that is not there: {:?}",
                    f.part
                ));
            }
        }
        if moments(rig, &timeline(rig, m)).iter().map(Vec::len).sum::<usize>() > PICTURES {
            return Err(format!("The motion {name:?} turns around too often"));
        }
    }
    if let Some(idle) = rig.idle.as_ref().filter(|i| !rig.motions.contains_key(*i)) {
        return Err(format!("There is no motion {idle:?}"));
    }
    if let Some(c) = &rig.glowing {
        rgb(c).ok_or_else(|| format!("{c} is no color. Use a name such as gold, or #ff8800"))?;
    }
    Ok(())
}

/// Where every part is when its motion is at a tick.
fn wholes(rig: &Rig, frames: &Timeline, tick: u32) -> Vec<Whole> {
    let root = Whole { at: [0.0; 3], turn: [0.0, 0.0, 0.0, 1.0], scale: [rig.scale; 3] };
    let mut out: Vec<Whole> = Vec::with_capacity(rig.parts.len());
    for p in &rig.parts {
        let from = p.parent.as_ref().and_then(|n| rig.parts.iter().position(|o| o.name == *n)).map_or(root, |i| out[i]);
        let more = frames.get(p.name.as_str()).map_or_else(RigPose::default, |f| sample(f, tick));
        out.push(from.then(&p.pose, &more));
    }
    out
}

/// The frames of a motion for each part that has some, one after the other.
type Timeline<'a> = BTreeMap<&'a str, Vec<(u32, RigPose)>>;

/// The place of the part that one goes along with.
fn parent(rig: &Rig, part: usize) -> Option<usize> {
    let name = rig.parts[part].parent.as_ref()?;
    rig.parts.iter().position(|o| o.name == *name)
}

/// How far a part turns in all between two poses of itself and of what it goes along with, in degrees at most.
fn turns(rig: &Rig, part: usize, between: impl Fn(&str) -> [Vec3; 2]) -> f32 {
    std::iter::successors(Some(part), |i| parent(rig, *i))
        .map(|i| {
            let [a, b] = between(&rig.parts[i].name);
            (0..3).map(|i| (b[i] - a[i]).abs()).sum::<f32>()
        })
        .sum()
}

fn timeline<'a>(rig: &Rig, motion: &'a Motion) -> Timeline<'a> {
    let mut frames = Timeline::new();
    for f in &motion.frames {
        frames.entry(&f.part).or_default().push((f.tick, f.pose));
    }
    frames.values_mut().for_each(|l| l.sort_by_key(|f| f.0));
    // On the way to its first frame a part goes straight there, so where it comes from only matters for a long turn.
    let late = |n: &str| frames.get(n).map(|l| l[0]).filter(|f| f.0 > 0).map_or([0.0; 3], |f| f.1.turn);
    if (0..rig.parts.len()).any(|i| turns(rig, i, |n| [[0.0; 3], late(n)]) >= 180.0) {
        for l in frames.values_mut().filter(|l| l[0].0 > 0) {
            l.insert(0, (0, RigPose::default()));
        }
    }
    frames
}

/// The ticks for which each part has a picture: its frames, those of what it goes along with, and steps in between when
/// it turns so far that clients would take the short way, or see no turn at all.
fn moments(rig: &Rig, frames: &Timeline) -> Vec<Vec<u32>> {
    let mut times: Vec<Vec<u32>> = Vec::with_capacity(rig.parts.len());
    for (i, p) in rig.parts.iter().enumerate() {
        let mut all: Vec<u32> = frames.get(p.name.as_str()).into_iter().flatten().map(|f| f.0).collect();
        if let Some(i) = parent(rig, i) {
            all.extend(&times[i]);
        }
        all.sort_unstable();
        all.dedup();
        let turn = |n: &str, tick| frames.get(n).map_or([0.0; 3], |f| sample(f, tick).turn);
        let mut steps = Vec::new();
        for pair in all.windows(2) {
            let (from, ticks) = (pair[0], pair[1] - pair[0]);
            let far = turns(rig, i, |n| [turn(n, pair[0]), turn(n, pair[1])]);
            if far >= 180.0 {
                let count = ((far / STEP).ceil() as u32).min(ticks);
                steps.extend((1..count).map(|k| from + (u64::from(ticks) * u64::from(k) / u64::from(count)) as u32));
            }
        }
        all.extend(steps);
        all.sort_unstable();
        times.push(all);
    }
    times
}

/// Brings a part to a pose within so many ticks, whatever it does at the moment.
fn go(id: i32, comp: Option<usize>, whole: &Whole, block: bool, within: i32) -> Bytes {
    show::data(id, comp, |w| {
        entry(w, 8, INT, |w| w.write_varint(0));
        entry(w, 9, INT, |w| w.write_varint(within));
        write_whole(w, whole, block);
    })
}

fn is_block(rig: &Rig, part: usize) -> bool {
    matches!(rig.parts[part].shows, RigShows::Block(_))
}

fn reel(rig: &Rig, motion: &Motion, ids: &[Option<i32>], comp: Option<usize>) -> Reel {
    let frames = timeline(rig, motion);
    let times = moments(rig, &frames);
    let (mut pictures, mut parts) = (Vec::new(), Vec::new());
    for (i, id) in ids.iter().enumerate() {
        let (Some(id), Some(first)) = (id, times[i].first().copied()) else { continue };
        parts.push(i);
        let mut go = |tick: u32, to: u32, within: u32| {
            let whole = wholes(rig, &frames, to)[i];
            pictures.push(Picture { tick, packet: go(*id, comp, &whole, is_block(rig, i), within as i32) });
        };
        // Into the first picture, which comes at once unless the motion begins later.
        if first > 0 {
            go(0, first, first);
        } else if !motion.repeat || times[i].len() == 1 {
            go(0, 0, 2.min(motion.ticks));
        }
        for pair in times[i].windows(2) {
            if pair[0] < motion.ticks {
                go(pair[0], pair[1], pair[1] - pair[0]);
            }
        }
    }
    pictures.sort_by_key(|p| p.tick);
    Reel { ticks: motion.ticks, repeat: motion.repeat, pictures, parts }
}

/// The rig as it is shown.
pub fn thing(mut ids: Ids, p: &Placed, key: u32, world: World, moves: Option<&Moves>) -> Thing {
    let (rig, rt): (&Rig, &TenantRuntime) = (&p.rig, ids.runtime());
    let comp = rt.compression();
    let at = [p.at.x, p.at.y, p.at.z];
    let rest = wholes(rig, &BTreeMap::new(), 0);
    let mut out = Panel::default();
    let mut made: Vec<Option<i32>> = Vec::with_capacity(rig.parts.len());
    let glow = rig.glowing.as_deref().and_then(rgb);
    let mut tallest: f32 = 0.0;
    for (part, whole) in rig.parts.iter().zip(&rest) {
        let kind = match &part.shows {
            RigShows::Nothing => {
                made.push(None);
                continue;
            }
            RigShows::Item(_) => "item_display",
            RigShows::Block(_) => "block_display",
            RigShows::Text(_) => "text_display",
        };
        tallest = tallest.max(whole.at[1].abs() + whole.scale[1]);
        let (id, born) = show::display(&mut ids, kind, at, (p.at.yaw, p.at.pitch), (true, true));
        made.push(Some(id));
        out.still.push(born);
        let glide = ids.glide();
        out.still.push(show::data(id, comp, |w| {
            if glow.is_some() {
                entry(w, 0, BYTE, |w| w.write_u8(0x40));
            }
            if glide > 0 {
                entry(w, 10, INT, |w| w.write_varint(i32::from(glide)));
            }
            write_whole(w, whole, matches!(part.shows, RigShows::Block(_)));
            let billboard = BILLBOARDS.iter().position(|b| *b == billboard(part.billboard)).unwrap_or(0);
            entry(w, 15, BYTE, |w| w.write_u8(billboard as u8));
            if let Some(b) = rig.brightness {
                let b = i32::from(b.min(15));
                entry(w, 16, INT, |w| w.write_varint(b << 4 | b << 20));
            }
            entry(w, 17, FLOAT, |w| w.write_f32((rig.view_distance / 64.0 + 0.2).max(1.0) as f32));
            if let Some(color) = glow {
                entry(w, 22, INT, |w| w.write_varint(color as i32));
            }
            match &part.shows {
                RigShows::Item(item) => {
                    let stack = values::stack(item).unwrap_or(atomic_protocol::items::ItemStack::EMPTY);
                    entry(w, 23, ITEM, |w| atomic_protocol::packets::write_slot(w, stack));
                }
                RigShows::Block(block) => {
                    let state = values::state(block).unwrap_or_default();
                    entry(w, 23, BLOCK, |w| w.write_varint(i32::from(state)));
                }
                RigShows::Text(text) => {
                    entry(w, 23, COMPONENT, |w| values::text(text).write_nbt(w));
                    entry(w, 24, INT, |w| w.write_varint(1_000_000));
                    entry(w, 25, INT, |w| w.write_varint(0));
                    entry(w, 27, BYTE, |w| w.write_u8(1));
                }
                RigShows::Nothing => {}
            }
        }));
        out.ids.push(id);
    }
    if let Some([width, height]) = rig.click {
        let (id, packets) = show::click_box(&mut ids, at, f64::from(width), f64::from(height));
        out.still.extend(packets);
        out.ids.push(id);
        out.click = Some(id);
        tallest = tallest.max(height).max(width);
    }
    let reels = rig.motions.iter().map(|(name, m)| (name.clone(), reel(rig, m, &made, comp))).collect();
    let back = |(i, id): (usize, &Option<i32>)| Some(go((*id)?, comp, &rest[i], is_block(rig, i), BACK));
    let moves = (!rig.motions.is_empty()).then(|| Moves {
        reels: Arc::new(reels),
        backs: Arc::new(made.iter().enumerate().map(back).collect()),
        idle: rig.idle.clone(),
        now: moves.and_then(|m| m.now.clone()).filter(|m| rig.motions.contains_key(m)),
        // Those that are made together do not move as one.
        begun: moves.map_or(u64::from(key) * 7 % 40, |m| m.begun),
        // All of it was made just now, in its usual pose.
        seen: None,
    });
    let common = Common { view_distance: rig.view_distance, clickable: rig.click.is_some(), ..Common::default() };
    Thing::of_rig(ids, key, world, world.dimension(p.dim), at, common, f64::from(tallest) + 2.0, out, moves)
}

/// A color by its name or as `#rrggbb`.
fn rgb(color: &str) -> Option<u32> {
    const NAMES: [(&str, u32); 16] = [
        ("black", 0),
        ("dark_blue", 0xaa),
        ("dark_green", 0xaa00),
        ("dark_aqua", 0xaaaa),
        ("dark_red", 0xaa_0000),
        ("dark_purple", 0xaa_00aa),
        ("gold", 0xff_aa00),
        ("gray", 0xaa_aaaa),
        ("dark_gray", 0x55_5555),
        ("blue", 0x55_55ff),
        ("green", 0x55_ff55),
        ("aqua", 0x55_ffff),
        ("red", 0xff_5555),
        ("light_purple", 0xff_55ff),
        ("yellow", 0xff_ff55),
        ("white", 0xff_ffff),
    ];
    match color.strip_prefix('#') {
        Some(digits) if digits.len() == 6 => u32::from_str_radix(digits, 16).ok(),
        Some(_) => None,
        None => NAMES.iter().find(|n| n.0 == color).map(|n| n.1),
    }
}

fn billboard(b: Billboard) -> &'static str {
    match b {
        Billboard::Fixed => "fixed",
        Billboard::Vertical => "vertical",
        Billboard::Horizontal => "horizontal",
        Billboard::Center => "center",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_plugin_api::{Item, RigPart};

    fn close(a: Vec3, b: Vec3) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1.0e-4)
    }

    #[test]
    fn parts_go_along_with_others() {
        let rig = Rig::new()
            .scale(2.0)
            .part(RigPart::nothing("body").at([0.0, 1.0, 0.0]).turn([0.0, 90.0, 0.0]))
            .part(RigPart::item("tail", Item::new("stick")).parent("body").at([0.0, 0.0, -1.0]).scale(0.5));
        let all = wholes(&rig, &BTreeMap::new(), 0);
        assert!(
            close(all[0].at, [0.0, 2.0, 0.0]) && close(all[1].at, [-2.0, 2.0, 0.0]),
            "{:?} {:?}",
            all[0].at,
            all[1].at
        );
        assert!(close(all[1].scale, [1.0; 3]));
    }

    #[test]
    fn there_is_something_between_two_frames() {
        let pose = |x| RigPose { at: [x, 0.0, 0.0], ..RigPose::default() };
        let frames = [(10, pose(1.0)), (20, pose(3.0))];
        let x = |t| sample(&frames, t).at[0];
        assert_eq!((x(0), x(10), x(15), x(20), x(99)), (1.0, 1.0, 2.0, 3.0, 3.0));
    }

    #[test]
    fn motions_follow_each_other() {
        let rig = Rig::new()
            .part(RigPart::item("a", Item::new("stick")))
            .motion(
                "swim",
                Motion::repeating(20).turn(0, "a", [0.0; 3]).turn(10, "a", [0.0, 30.0, 0.0]).turn(20, "a", [0.0; 3]),
            )
            .motion("jump", Motion::once(8).shift(0, "a", [0.0; 3]).shift(8, "a", [0.0, 1.0, 0.0]))
            .idle("swim");
        check(&rig).unwrap();
        let mut moves = moves(&rig);
        let due = |m: &mut Moves, t| due(m, t).len();
        assert_eq!([0, 5, 10, 20, 30].map(|t| due(&mut moves, t)), [1, 0, 1, 1, 1]);
        assert!(moves.play(Some("jump".into()), 31) && !moves.play(Some("fly".into()), 31));
        assert_eq!(due(&mut moves, 31), 2);
        assert_eq!(due(&mut moves, 38), 0);
        // Back to swimming, from its beginning.
        assert_eq!(due(&mut moves, 39), 1);
        assert_eq!([48, 49].map(|t| due(&mut moves, t)), [0, 1]);
    }

    /// The motions of a rig whose parts have the ids 0, 1, 2 and so on.
    fn moves(rig: &Rig) -> Moves {
        check(rig).unwrap();
        let ids: Vec<Option<i32>> = (0..rig.parts.len()).map(|i| Some(i as i32)).collect();
        let rest = wholes(rig, &Timeline::new(), 0);
        Moves {
            reels: Arc::new(rig.motions.iter().map(|(n, m)| (n.clone(), reel(rig, m, &ids, None))).collect()),
            backs: Arc::new(ids.iter().enumerate().map(|(i, id)| Some(go((*id)?, None, &rest[i], false, BACK))).collect()),
            idle: rig.idle.clone(),
            now: None,
            begun: 0,
            seen: None,
        }
    }

    fn due(m: &mut Moves, tick: u64) -> Vec<Bytes> {
        let mut out = Vec::new();
        m.due(tick, &mut out);
        out
    }

    #[test]
    fn what_a_motion_leaves_goes_back() {
        let stick = |n: &str| RigPart::item(n, Item::new("stick"));
        let rig = Rig::new()
            .part(stick("body"))
            .part(stick("tail").parent("body").at([0.0, 0.0, -1.0]))
            .part(stick("hat"))
            .motion("swim", Motion::repeating(20).turn(0, "tail", [0.0; 3]).turn(10, "tail", [0.0, 30.0, 0.0]).turn(20, "tail", [0.0; 3]))
            .motion("nod", Motion::once(6).turn(3, "hat", [30.0, 0.0, 0.0]))
            .motion("hop", Motion::once(10).shift(5, "body", [0.0, 1.0, 0.0]));
        let all = moves(&rig);
        let back = |i: usize| all.backs[i].clone().unwrap();

        // With a usual motion: the tail is a matter of that, and the body goes back.
        let mut m = Moves { idle: Some("swim".into()), ..moves(&rig) };
        assert_eq!(due(&mut m, 0).len(), 1);
        assert!(m.play(Some("hop".into()), 5));
        let out = due(&mut m, 5);
        assert_eq!(out.len(), 2, "the body jumps, and the tail with it");
        assert!((6..15).all(|t| due(&mut m, t).is_empty()));
        let out = due(&mut m, 15);
        assert!(out.len() == 2 && out[0] == back(0), "the body is back, and the tail swims");
        assert!((16..25).all(|t| due(&mut m, t).is_empty()), "once is enough");

        // One that is interrupted by another, by `rest` or by nothing at all.
        let mut m = moves(&rig);
        assert!(m.play(Some("hop".into()), 0) && due(&mut m, 0).len() == 2);
        assert!(m.play(Some("nod".into()), 2));
        let out = due(&mut m, 2);
        assert!(out.len() == 3 && out[..2] == [back(0), back(1)]);
        assert!(m.play(None, 4));
        assert_eq!(due(&mut m, 4), [back(2)]);
        assert!(m.play(Some("hop".into()), 30) && due(&mut m, 30).len() == 2);
        assert_eq!(due(&mut m, 40), [back(0), back(1)]);
        assert!(due(&mut m, 41).is_empty());
        // The same one again has nothing to bring back.
        assert!(m.play(Some("nod".into()), 50) && due(&mut m, 50).len() == 1);
        assert!(m.play(Some("nod".into()), 52) && due(&mut m, 52).len() == 1);
    }

    #[test]
    fn long_turns_have_steps() {
        let stick = |n: &str| RigPart::item(n, Item::new("stick"));
        let rig = Rig::new().part(stick("body")).part(stick("tail").parent("body"));
        let times = |m: Motion| moments(&rig, &timeline(&rig, &m));
        // All the way around, also when it only says where that ends.
        let around = vec![0, 2, 4, 6, 8];
        assert_eq!(times(Motion::once(16).turn(8, "body", [360.0, 0.0, 0.0])), [around.clone(), around.clone()]);
        assert_eq!(times(Motion::repeating(8).turn(0, "body", [0.0; 3]).turn(8, "body", [0.0, 0.0, -360.0]))[0], around);
        // Less than half of it goes the right way by itself.
        assert_eq!(times(Motion::once(9).turn(0, "body", [0.0; 3]).turn(9, "body", [0.0, 170.0, 0.0]))[0], [0, 9]);
        assert_eq!(times(Motion::once(9).turn(9, "body", [0.0, 170.0, 0.0]))[0], [9]);
        // What a part goes along with turns it, too.
        let both = Motion::once(6).turn(6, "body", [0.0, 100.0, 0.0]).turn(6, "tail", [0.0, 100.0, 0.0]);
        assert_eq!(times(both), [vec![0, 6], vec![0, 2, 4, 6]]);
        // There is no more than one picture in a tick.
        assert_eq!(times(Motion::once(3).turn(3, "body", [3600.0, 0.0, 0.0]))[0], [0, 1, 2, 3]);

        // Each step is a turn that clients can follow.
        let m = Motion::once(16).turn(8, "body", [360.0, 0.0, 0.0]);
        let frames = timeline(&rig, &m);
        let q = |t| wholes(&rig, &frames, t)[0].turn;
        for pair in around.windows(2) {
            let (a, b) = (q(pair[0]), q(pair[1]));
            let dot: f32 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
            assert!((2.0 * dot.abs().min(1.0).acos().to_degrees() - 90.0).abs() < 0.1);
        }
    }

    #[test]
    fn mistakes_are_named() {
        let fails = |rig: Rig, part: &str| assert!(check(&rig).unwrap_err().contains(part), "{:?}", check(&rig));
        let stick = || RigPart::item("a", Item::new("stick"));
        fails(Rig::new(), "1 to 64 parts");
        fails(Rig::new().part(stick()).part(stick()), "two parts");
        fails(Rig::new().part(stick().parent("b")), "parent");
        fails(Rig::new().part(stick()).idle("swim"), "no motion");
        fails(Rig::new().part(stick()).motion("m", Motion::once(5).turn(6, "a", [0.0; 3])), "after its end");
        fails(Rig::new().part(RigPart::item("a", Item::new("nonsense"))), "nonsense");
        let spin = (1..=900).fold(Motion::once(72_000), |m, i| m.turn(i * 80, "a", [0.0, if i % 2 == 0 { 9999.0 } else { -9999.0 }, 0.0]));
        fails(Rig::new().part(stick()).motion("spin", spin), "too often");
    }
}
