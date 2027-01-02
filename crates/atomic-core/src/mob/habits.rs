//! What single kinds do now and then: errands to a block (`MoveToBlockGoal`), doors, walks through
//! villages, caravans, shoulders to sit on, and the games of dolphins.

use super::foxes::lies_near;
use super::goals::{half, Cond, COMBAT, JUMP, LOOK, MOVE, PEACEFUL, TARGET};
use super::living::move_relative;
use super::nav::bottom_center;
use super::special::Special;
use super::{cos, index_of, sin, Cx, Ent, ItemStack, RAD};
use crate::mob_ai::WorldMob;
use crate::vanilla::nbt::Tag;
use atomic_data::block_state::{get_property, with_property};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::physics::{block_collisions, Aabb};
use atomic_world::sculk::Event;
use atomic_world::vredstone::{rel, tagged, Dir};
use std::f64::consts::{FRAC_PI_2, PI};

fn named(st: u16, n: &str) -> bool {
    atomic_data::block_def_for_state(st).name == n
}

/// What takes a mob to a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// `CatLieOnBedGoal`, `CatSitOnBlockGoal`
    Bed,
    Seat,
    /// `RaidGardenGoal`
    Garden,
    /// `FoxEatBerriesGoal`
    Berries,
    /// `TurtleLayEggGoal`
    Lay,
    /// `ZombieAttackTurtleEggGoal`
    Trample,
    /// `DrownedGoToBeachGoal`
    Beach,
}

#[derive(Debug, Clone, Copy)]
pub struct Errand {
    what: What,
    at: BlockPos,
    tries: i32,
    stay: i32,
    there: bool,
    next: i32,
    /// Ticks at the block, or whether there is something to do
    waited: i32,
}

pub fn errand(what: What) -> Habit {
    Habit::Errand(Errand { what, at: BlockPos::new(0, 0, 0), tries: 0, stay: 0, there: false, next: 0, waited: 0 })
}

#[derive(Debug, Clone, Copy)]
pub enum Habit {
    Errand(Errand),
    /// `CatRelaxOnOwnerGoal`
    Cuddle {
        owner: i32,
        at: BlockPos,
        time: i32,
    },
    /// `RandomStandGoal`
    Rear {
        next: i32,
    },
    /// `LlamaFollowCaravanGoal`
    Caravan {
        speed: f64,
        wait: i32,
    },
    /// `LandOnOwnersShoulderGoal`
    Shoulder {
        sat: bool,
    },
    /// `FollowMobGoal`
    Follow {
        whom: i32,
        recalc: i32,
        water: f32,
    },
    /// `TurtleTravelGoal`
    Travel {
        to: Option<BlockPos>,
        stuck: bool,
    },
    /// `DrownedGoToWaterGoal`, `DrownedSwimUpGoal`
    IntoWater {
        to: [f64; 3],
    },
    Surface {
        stuck: bool,
    },
    /// `MoveThroughVillageGoal`; `seen` are the points it has been to
    Village {
        to: BlockPos,
        seen: [u32; 8],
        n: u8,
    },
    /// `BreakDoorGoal`, `OpenDoorGoal`: `takes` ticks to break it, or 0 to open it
    Door {
        takes: i32,
        at: BlockPos,
        way: [f32; 2],
        time: i32,
        last: i32,
        passed: bool,
    },
    /// `VindicatorJohnnyAttackGoal`
    Johnny {
        found: i32,
    },
    /// `PolarBearAttackPlayersGoal`
    Cubs {
        found: i32,
    },
    /// Dolphins
    Breathe,
    /// `TryFindWaterGoal`
    Land,
    Treasure {
        stuck: bool,
        to: Option<BlockPos>,
    },
    SwimWith {
        whom: i32,
    },
    Leap {
        breached: bool,
    },
    Play {
        cooldown: i32,
    },
}

pub fn traits(h: &Habit) -> (u8, bool) {
    match h {
        Habit::Errand(_) => (MOVE | JUMP, true),
        Habit::Cuddle { .. } => (0, false),
        Habit::Rear { .. } => (0, true),
        Habit::Caravan { .. } | Habit::Travel { .. } | Habit::IntoWater { .. } | Habit::Village { .. } => (MOVE, false),
        Habit::Land | Habit::Shoulder { .. } | Habit::Surface { .. } | Habit::Play { .. } => (0, false),
        Habit::Follow { .. } | Habit::Breathe | Habit::Treasure { .. } | Habit::SwimWith { .. } => (MOVE | LOOK, false),
        Habit::Door { takes, .. } => (if *takes == 6 { MOVE } else { 0 }, true),
        Habit::Johnny { .. } | Habit::Cubs { .. } => (TARGET, false),
        Habit::Leap { .. } => (MOVE | JUMP, false),
    }
}

/// `isInterruptable`
pub fn interruptible(h: &Habit) -> bool {
    !matches!(h, Habit::Breathe | Habit::Treasure { .. } | Habit::Leap { .. } | Habit::Shoulder { sat: true })
}

/// `findNearestBlock`: rings outwards, alternating up and down.
fn nearest_block(c: &Cx, h: i32, v: i32, first: i32, ok: impl Fn(&Cx, BlockPos) -> bool) -> Option<BlockPos> {
    let b = c.block();
    let after = |n: i32| if n > 0 { -n } else { 1 - n };
    let mut y = first;
    while y <= v {
        for r in 0..h {
            let mut x = 0;
            while x <= r {
                let mut z = if x < r && x > -r { r } else { 0 };
                while z <= r {
                    let q = BlockPos::new(b.x + x, b.y + y - 1, b.z + z);
                    if c.w().is_ready(atomic_world::ChunkPos::from_block(q.x, q.z)) && c.within_home(q) && ok(c, q) {
                        return Some(q);
                    }
                    z = after(z);
                }
                x = after(x);
            }
        }
        y = after(y);
    }
    None
}

impl Errand {
    /// Speed, how far and how high it looks, and where it begins.
    fn reach(&self) -> (f64, i32, i32, i32) {
        match self.what {
            What::Bed => (1.1, 8, 6, -2),
            What::Seat => (0.8, 8, 1, 0),
            What::Garden => (0.7f32 as f64, 16, 1, 0),
            What::Berries => (1.2f32 as f64, 12, 1, 0),
            What::Lay => (1.0, 16, 1, 0),
            What::Trample => (1.0, 24, 3, 0),
            What::Beach => (1.0, 8, 2, 0),
        }
    }

    /// `isValidTarget`
    fn fits(&self, c: &Cx, p: BlockPos) -> bool {
        let st = c.state(p);
        let up = c.state(rel(p, Dir::Up));
        match self.what {
            What::Bed => blocks::is_air(up) && tagged(st, "beds"),
            What::Seat => {
                blocks::is_air(up)
                    && match atomic_data::block_def_for_state(st).name {
                        "chest" => !c.g.players.values().any(|o| o.dimension == c.dim && o.looks_into(p)),
                        "furnace" => get_property(st, "lit") == Some("true"),
                        _ => tagged(st, "beds") && get_property(st, "part") != Some("head"),
                    }
            }
            What::Garden => {
                self.waited != 1
                    && named(st, "farmland")
                    && c.m().keep.as_ref().is_none_or(|_| super::hurt::note(c.m(), "MoreCarrotTicks") <= 0.0)
                    && ripe(up)
            }
            What::Berries => super::foxes::berries(st),
            What::Lay => blocks::is_air(up) && tagged(st, "sand"),
            What::Trample => {
                named(st, "turtle_egg")
                    && blocks::is_air(up)
                    && blocks::is_air(c.state(BlockPos::new(p.x, p.y + 2, p.z)))
            }
            What::Beach => {
                blocks::is_air(up)
                    && blocks::is_air(c.state(BlockPos::new(p.x, p.y + 2, p.z)))
                    && atomic_data::state_props::face_sturdy(st, 1)
            }
        }
    }

    fn goal(&self) -> [f64; 3] {
        [self.at.x as f64 + 0.5, self.at.y as f64 + 1.0, self.at.z as f64 + 0.5]
    }

    fn can_use(&mut self, c: &mut Cx) -> bool {
        let may = match self.what {
            What::Bed => c.m().tame() && !c.m().sitting && !matches!(c.ai().special, Special::Cat { lies: true, .. }),
            What::Seat => c.m().tame() && !c.m().sitting,
            What::Garden => {
                if self.next <= 0 {
                    if !c.mob_griefing() {
                        return false;
                    }
                    self.waited = 0;
                }
                true
            }
            What::Berries => !super::foxes::is(c, super::foxes::SLEEPS),
            What::Lay => {
                matches!(c.ai().special, Special::Turtle { eggs: true, home, .. } if c.dist2(middle(home)) < 81.0)
            }
            What::Trample => c.mob_griefing(),
            What::Beach => true,
        };
        if !may {
            return false;
        }
        if self.next > 0 {
            self.next -= 1;
            return false;
        }
        self.next = if self.what == What::Bed { 40 } else { half(200 + c.rng().int(200)) };
        let (_, h, v, first) = self.reach();
        let me = *self;
        let Some(p) = nearest_block(c, h, v, first, |c, p| me.fits(c, p)) else { return false };
        self.at = p;
        match self.what {
            What::Garden => self.waited = 2,
            What::Trample => self.next = half(20),
            What::Beach => return !c.bright_outside() && c.ai().in_water && c.m().y >= (sea_level(c) - 3) as f64,
            _ => {}
        }
        true
    }

    fn continues(&mut self, c: &mut Cx) -> bool {
        let me = Errand { waited: 0, ..*self };
        let raids = self.what != What::Garden || self.waited == 2;
        let lays = self.what != What::Lay
            || matches!(c.ai().special, Special::Turtle { eggs: true, home, .. } if c.dist2(middle(home)) < 81.0);
        raids && lays && self.tries >= -self.stay && self.tries <= 1200 && me.fits(c, self.at)
    }

    fn start(&mut self, c: &mut Cx) {
        match self.what {
            What::Bed | What::Seat | What::Berries => {
                c.aim().sits = false;
                if self.what == What::Berries {
                    c.mm().sitting = false;
                    self.waited = 0;
                }
            }
            What::Trample => self.waited = 0,
            What::Beach => search_land(c, false),
            _ => {}
        }
        let (to, speed) = (self.goal(), self.reach().0);
        c.go_to(to, speed);
        self.tries = 0;
        let n = c.rng().int(1200) + 1200;
        self.stay = c.rng().int(n) + 1200;
    }

    fn stop(&mut self, c: &mut Cx) {
        match self.what {
            What::Bed => lie(c, false),
            What::Seat => c.aim().sits = false,
            What::Trample => c.aim().fall_distance = 1.0,
            _ => {}
        }
    }

    fn walk(&mut self, c: &mut Cx) {
        let near = match self.what {
            What::Berries => 2.0,
            What::Trample => 1.14,
            _ => 1.0,
        };
        let up = middle(rel(self.at, Dir::Up));
        if c.dist2(up) < near * near {
            self.there = true;
            self.tries -= 1;
            return;
        }
        self.there = false;
        self.tries += 1;
        if self.tries % if self.what == What::Berries { 100 } else { 40 } == 0 {
            let (to, speed) = (self.goal(), self.reach().0);
            c.go_to(to, speed);
        }
    }

    fn run(&mut self, c: &mut Cx) {
        if self.what == What::Berries {
            if self.there {
                if self.waited >= 40 {
                    super::foxes::picks_berries(c, self.at);
                } else {
                    self.waited += 1;
                }
            } else if c.rng().f32() < 0.05 {
                c.sound("entity.fox.sniff", 1.0, 1.0);
            }
        }
        self.walk(c);
        match self.what {
            What::Bed => {
                c.aim().sits = false;
                lie(c, self.there);
            }
            What::Seat => c.aim().sits = self.there,
            What::Garden => self.raids(c),
            What::Lay => self.lays(c),
            What::Trample => self.tramples(c),
            _ => {}
        }
    }

    fn raids(&mut self, c: &mut Cx) {
        let to = self.goal();
        c.look_at(to, 10.0, 40.0);
        if !self.there {
            return;
        }
        let p = rel(self.at, Dir::Up);
        let st = c.state(p);
        if self.waited == 2 && named(st, "carrots") && c.may_alter(p) {
            let age: i32 = get_property(st, "age").and_then(|a| a.parse().ok()).unwrap_or(0);
            if age == 0 {
                c.set_block(p, blocks::AIR, 2);
                c.rt.destroy_block(c.g, c.dim, p, true, c.interner);
            } else {
                let id = c.id;
                c.set_block(p, with_property(st, "age", &(age - 1).to_string()).unwrap_or(st), 2);
                c.g.block_event(c.dim, Event::BlockChange, p, id);
                c.g.level_event(c.dim, 2001, p, st as i32, false, c.rt.compression());
            }
            super::raids::set_note(c.mm(), "MoreCarrotTicks", crate::vanilla::nbt::Tag::Int(40));
        }
        self.waited = 0;
        self.next = 10;
    }

    fn lays(&mut self, c: &mut Cx) {
        let Special::Turtle { laying, .. } = c.ai().special else { return };
        if c.ai().in_water || !self.there {
            return;
        }
        if laying < 1 {
            turtle(c, |_, l| *l = 1);
        } else if laying > 200 {
            let n = c.rng().int(4) + 1;
            let p = c.pos();
            let pitch = 0.9 + c.rng().f32() * 0.2;
            let b = c.block();
            c.g.play_sound(
                c.dim,
                (b.x as f64 + 0.5, b.y as f64 + 0.5, b.z as f64 + 0.5),
                "entity.turtle.lay_egg",
                4,
                0.3,
                pitch,
                None,
                c.rt.compression(),
            );
            let _ = p;
            let at = rel(self.at, Dir::Up);
            let egg = atomic_data::default_state_by_name("turtle_egg").unwrap_or(0);
            let egg = with_property(egg, "eggs", &n.to_string()).unwrap_or(egg);
            let id = c.id;
            c.set_block(at, egg, 3);
            c.g.game_event(c.dim, Event::BlockPlace, middle(at), id, egg);
            turtle(c, |e, l| (*e, *l) = (false, 0));
            c.mm().love_ticks = 600;
        }
        if matches!(c.ai().special, Special::Turtle { laying, .. } if laying > 0) {
            turtle(c, |_, l| *l += 1);
        }
    }

    /// `RemoveBlockGoal.tick`
    fn tramples(&mut self, c: &mut Cx) {
        if !self.there {
            return;
        }
        let b = c.block();
        let around = [
            b,
            rel(b, Dir::Down),
            rel(b, Dir::West),
            rel(b, Dir::East),
            rel(b, Dir::North),
            rel(b, Dir::South),
            BlockPos::new(b.x, b.y - 2, b.z),
        ];
        let Some(p) = around.into_iter().find(|p| named(c.state(*p), "turtle_egg")) else { return };
        let v = c.vel();
        if self.waited > 0 {
            c.set_vel([v[0], 0.3, v[2]]);
            let r = c.rng();
            let d = [0; 3].map(|_| (r.f32() - 0.5) * 0.08);
            let egg = atomic_data::item_id_by_name("egg").map(|i| i as i32);
            c.rt.particles(
                c.g,
                c.dim,
                ("item", egg),
                [p.x as f64 + 0.5, p.y as f64 + 0.7, p.z as f64 + 0.5],
                3,
                d,
                0.15,
            );
        }
        if self.waited % 2 == 0 {
            c.set_vel([v[0], -0.3, v[2]]);
            if self.waited % 6 == 0 {
                let pitch = 0.9 + c.rng().f32() * 0.2;
                let m = middle(self.at);
                c.g.play_sound(
                    c.dim,
                    (m[0], m[1], m[2]),
                    "entity.zombie.destroy_egg",
                    5,
                    0.5,
                    pitch,
                    None,
                    c.rt.compression(),
                );
            }
        }
        if self.waited > 60 && c.may_alter(p) {
            c.set_block(p, blocks::AIR, 3);
            for _ in 0..20 {
                let r = c.rng();
                let d = [0; 3].map(|_| (r.gaussian() * 0.02) as f32);
                c.rt.send_particles(c.g, c.dim, "poof", [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5], 1, d, 0.15);
            }
            let pitch = 0.9 + c.rng().f32() * 0.2;
            let m = middle(p);
            c.g.play_sound(
                c.dim,
                (m[0], m[1], m[2]),
                "entity.turtle.egg_break",
                4,
                0.7,
                pitch,
                None,
                c.rt.compression(),
            );
        }
        self.waited += 1;
    }
}

fn ripe(st: u16) -> bool {
    named(st, "carrots") && get_property(st, "age") == Some("7")
}

fn middle(p: BlockPos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

fn sea_level(c: &Cx) -> i32 {
    c.w().source.sea_level()
}

fn lie(c: &mut Cx, on: bool) {
    if let Special::Cat { lies, .. } = &mut c.aim().special {
        *lies = on;
    }
}

fn relax(c: &mut Cx, on: bool) {
    if let Special::Cat { relaxes, .. } = &mut c.aim().special {
        *relaxes = on;
    }
}

fn turtle(c: &mut Cx, f: impl FnOnce(&mut bool, &mut u16)) {
    if let Special::Turtle { eggs, laying, .. } = &mut c.aim().special {
        f(eggs, laying);
    }
}

fn search_land(c: &mut Cx, on: bool) {
    if let Special::Drowned { searching } = &mut c.aim().special {
        *searching = on;
    }
}

/// Water at a block
fn wet(c: &Cx, p: BlockPos) -> bool {
    state_bits::fluid_kind(c.state(p)) == 1
}

fn block(p: [f64; 3]) -> BlockPos {
    BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
}

/// Another cat lies where this one wants to.
fn occupied(c: &Cx, p: BlockPos) -> bool {
    let b = Aabb {
        min: [p.x as f64 - 2.0, p.y as f64 - 2.0, p.z as f64 - 2.0],
        max: [p.x as f64 + 3.0, p.y as f64 + 3.0, p.z as f64 + 3.0],
    };
    c.mobs_in(&b).any(|e| index_of(c.g, e.id).is_some_and(|i| matches!(c.g.mobs[i].ai.as_ref().map(|a| a.special), Some(Special::Cat { lies, relaxes }) if lies || relaxes)))
}

fn hash(p: BlockPos) -> u32 {
    (p.x as u32).wrapping_mul(73_856_093)
        ^ (p.y as u32).wrapping_mul(19_349_663)
        ^ (p.z as u32).wrapping_mul(83_492_791)
        | 1
}

fn wooden_door(st: u16) -> bool {
    tagged(st, "mob_interactable_doors")
}

/// `DoorInteractGoal.canUse`
fn door_ahead(c: &Cx) -> Option<BlockPos> {
    if !c.ai().h_collision {
        return None;
    }
    let path = c.ai().nav.path.as_ref().filter(|p| !p.done())?;
    for n in path.nodes.iter().take(path.next + 2) {
        let p = BlockPos::new(n.x, n.y + 1, n.z);
        let (dx, dz) = (c.m().x - p.x as f64, c.m().z - p.z as f64);
        if dx * dx + dz * dz <= 2.25 && wooden_door(c.state(p)) {
            return Some(p);
        }
    }
    let p = rel(c.block(), Dir::Up);
    wooden_door(c.state(p)).then_some(p)
}

/// The point of a village next to a place it has not been to yet.
fn unseen(c: &Cx, at: BlockPos, seen: &[u32; 8]) -> Option<BlockPos> {
    let l = c.w().pois_near(at, 10, atomic_world::poi::Occupancy::Any, |_| true);
    l.into_iter().filter(|p| p.used > 0 && !seen.contains(&hash(p.pos))).map(|p| p.pos).next()
}

fn in_raid(c: &Cx) -> bool {
    c.g.raid_of(c.m()).is_some()
}

fn leashed(c: &Cx, id: i32) -> bool {
    c.g.holder_of(id).is_some()
}

/// `Llama.caravanHead`
fn head_of(c: &Cx, id: i32) -> Option<i32> {
    index_of(c.g, id).and_then(|i| match c.g.mobs[i].ai.as_ref().map(|a| a.special) {
        Some(Special::Llama { head, .. }) => head,
        _ => None,
    })
}

fn tail(c: &mut Cx, id: i32, to: Option<i32>) {
    if let Some(Special::Llama { tail, .. }) =
        index_of(c.g, id).and_then(|i| c.g.mobs[i].ai.as_mut()).map(|a| &mut a.special)
    {
        *tail = to;
    }
}

fn first_is_leashed(c: &Cx, id: i32, mut n: i32) -> bool {
    let mut at = id;
    while n <= 8 {
        let Some(h) = head_of(c, at) else { return false };
        if leashed(c, h) {
            return true;
        }
        n += 1;
        at = h;
    }
    false
}

pub fn can_use(c: &mut Cx, h: &mut Habit) -> bool {
    match h {
        Habit::Errand(e) => e.can_use(c),
        Habit::Cuddle { owner, at, .. } => {
            if !c.m().tame() || c.m().sitting {
                return false;
            }
            let Some(o) = c.owner_ent().filter(|o| o.player) else { return false };
            *owner = o.id;
            let asleep = c.g.players.get(&o.id).is_some_and(|p| p.sleep.bed.is_some());
            if !asleep || c.dist2_to(&o) > 100.0 {
                return false;
            }
            let b = o.block();
            let st = c.state(b);
            if !tagged(st, "beds") {
                return false;
            }
            let away = match get_property(st, "facing") {
                Some("north") => Dir::South,
                Some("south") => Dir::North,
                Some("west") => Dir::East,
                Some("east") => Dir::West,
                _ => return false,
            };
            *at = rel(b, away);
            !occupied(c, *at)
        }
        Habit::Rear { next } => {
            *next += 1;
            if *next > 0 && c.rng().int(1000) < *next {
                *next = -400;
                let busy = c.m().keep.as_ref().is_some_and(|k| k.rears > 0 || k.mouth > 0);
                return !busy && c.rng().int(10) == 0;
            }
            false
        }
        Habit::Caravan { .. } => {
            let id = c.id;
            if leashed(c, id) || head_of(c, id).is_some() {
                return false;
            }
            let b = c.bb();
            let b = Aabb {
                min: [b.min[0] - 9.0, b.min[1] - 4.0, b.min[2] - 9.0],
                max: [b.max[0] + 9.0, b.max[1] + 4.0, b.max[2] + 9.0],
            };
            let l: Vec<Ent> = c
                .mobs_in(&b)
                .filter(|e| atomic_data::entity_def(e.kind).is_some_and(|d| matches!(d.name, "llama" | "trader_llama")))
                .collect();
            let free = |c: &Cx, id: i32| {
                index_of(c.g, id).is_some_and(|i| {
                    !matches!(c.g.mobs[i].ai.as_ref().map(|a| a.special), Some(Special::Llama { tail: Some(_), .. }))
                })
            };
            let pick = |c: &Cx, ok: &dyn Fn(&Cx, i32) -> bool| {
                l.iter()
                    .filter(|e| ok(c, e.id) && free(c, e.id))
                    .map(|e| (c.dist2_to(e), e.id))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
            };
            let found = pick(c, &|c, i| head_of(c, i).is_some()).or_else(|| pick(c, &|c, i| leashed(c, i)));
            let Some((d, who)) = found.filter(|f| f.0 >= 4.0) else { return false };
            let _ = d;
            if !leashed(c, who) && !first_is_leashed(c, who, 1) {
                return false;
            }
            if let Special::Llama { head, .. } = &mut c.aim().special {
                *head = Some(who);
            }
            tail(c, who, Some(id));
            true
        }
        Habit::Shoulder { .. } => {
            let Some(o) = c.m().owner() else { return false };
            let ticks = c.ai().tick_count;
            let Some(p) = c.g.players.get(&o) else { return false };
            let fits = p.gamemode != 3 && !p.flying && p.moves.frozen == 0;
            fits && !c.rt.water_contact(c.g, o).0 && !c.m().sitting && ticks > 100
        }
        Habit::Follow { whom, .. } => {
            let b = c.bb().inflate(7.0);
            let me = c.m().entity_type_id;
            let e = c.mobs_in(&b).find(|e| e.kind != me && !e.invisible && !e.stand());
            *whom = e.map_or(0, |e| e.id);
            e.is_some()
        }
        Habit::Travel { .. } => {
            matches!(c.ai().special, Special::Turtle { going_home: false, eggs: false, .. }) && c.ai().in_water
        }
        Habit::IntoWater { to } => {
            if !c.bright_outside() || c.ai().in_water {
                return false;
            }
            let b = c.block();
            for _ in 0..10 {
                let r = c.rng();
                let (x, y, z) = (r.int(20) - 10, 2 - r.int(8), r.int(20) - 10);
                let q = BlockPos::new(b.x + x, b.y + y, b.z + z);
                if named(c.state(q), "water") {
                    *to = bottom_center(q);
                    return true;
                }
            }
            false
        }
        Habit::Surface { .. } => !c.bright_outside() && c.ai().in_water && c.m().y < (sea_level(c) - 2) as f64,
        Habit::Village { to, seen, .. } => {
            if c.bright_outside() {
                return false;
            }
            let b = c.block();
            c.index_pois(b, 48);
            if c.w().sections_to_village(b) > 6 {
                return false;
            }
            let l = *seen;
            let far = |c: &Cx, p: BlockPos| {
                if !c.w().is_village(p) {
                    return f64::NEG_INFINITY;
                }
                unseen(c, p, &l).map_or(f64::NEG_INFINITY, |q| {
                    -((q.x - b.x).pow(2) + (q.y - b.y).pow(2) + (q.z - b.z).pow(2)) as f64
                })
            };
            let Some(p) = c.land_pos_by(15, 7, far) else { return false };
            let Some(q) = unseen(c, block(p), seen) else { return false };
            *to = q;
            true
        }
        Habit::Door { takes, at, .. } => {
            let breaks = *takes > 0;
            if breaks && (!c.mob_griefing() || c.difficulty() != 3 && (*takes != 6 || c.difficulty() != 2)) {
                return false;
            }
            if c.name() != "zombie" && !matches!(c.name(), "husk" | "zombie_villager" | "zombified_piglin") {
                if !in_raid(c) || breaks && c.rng().int(half(10)) != 0 {
                    return false;
                }
            } else if super::hurt::note(c.m(), "CanBreakDoors") == 0.0 {
                return false;
            }
            let Some(p) = door_ahead(c) else { return false };
            *at = p;
            !breaks || get_property(c.state(p), "open") != Some("true") && c.may_alter(p)
        }
        Habit::Johnny { found } => {
            if super::hurt::note(c.m(), "Johnny") == 0.0 {
                return false;
            }
            let r = c.follow_range();
            let b = c.bb().inflate(r);
            let l: Vec<Ent> = c
                .mobs_in(&b)
                .chain(c.players().filter(|p| p.alive && p.bb().intersects(&b)))
                .filter(|e| !e.stand())
                .collect();
            let from = [c.m().x, c.eye_y(), c.m().z];
            let e = c.nearest_of(l, COMBAT.range(r), from, super::goals::Pred::Any);
            *found = e.map_or(0, |e| e.id);
            e.is_some()
        }
        Habit::Cubs { found } => {
            if c.m().is_baby || c.rng().int(half(20)) != 0 {
                return false;
            }
            let r = c.follow_range() * 0.5;
            let from = [c.m().x, c.eye_y(), c.m().z];
            let Some(e) = c.nearest_player(COMBAT.range(r), from, super::goals::Pred::Any) else { return false };
            *found = e.id;
            c.around(super::goals::Class::Is("polar_bear"), 8.0, 4.0).iter().any(|e| e.baby)
        }
        Habit::Breathe => c.ai().air < 140,
        Habit::Land => c.ai().on_ground && !wet(c, c.block()),
        Habit::Treasure { .. } => c.m().keep.as_ref().is_some_and(|k| k.got_fish) && c.ai().air >= 100,
        Habit::SwimWith { whom } => {
            let p = c.pos();
            let cond = Cond { see: false, ..PEACEFUL }.range(10.0);
            let e = c.nearest_player(cond, p, super::goals::Pred::Any);
            *whom = e.map_or(0, |e| e.id);
            e.is_some_and(|e| swims(c, e.id) && c.ai().target != Some(e.id))
        }
        Habit::Leap { .. } => {
            if c.rng().int(half(10)) != 0 {
                return false;
            }
            let (d, b) = (heading(c), c.block());
            [0, 1, 4, 5, 6, 7].iter().all(|k| {
                let q = BlockPos::new(b.x + d[0] * k, b.y, b.z + d[1] * k);
                let up = |n: i32| blocks::is_air(c.state(BlockPos::new(q.x, q.y + n, q.z)));
                wet(c, q) && !state_bits::blocks_motion(c.state(q)) && up(1) && up(2)
            })
        }
        Habit::Play { cooldown } => {
            *cooldown <= c.ai().tick_count as i32
                && (!c.m().worn(0).is_empty() || lies_near(c, 8.0, |_| true).is_some())
        }
    }
}

fn swims(c: &Cx, id: i32) -> bool {
    c.g.players.get(&id).is_some_and(|p| p.moves.swimming)
}

/// `getMotionDirection`
fn heading(c: &Cx) -> [i32; 2] {
    let v = c.vel();
    let yaw = if v[0] == 0.0 && v[2] == 0.0 { c.m().yaw } else { super::yaw_to(v[0], v[2]) };
    [[0, 1], [-1, 0], [0, -1], [1, 0]][(yaw as f64 / 90.0 + 0.5).floor().rem_euclid(4.0) as usize]
}

pub fn continues(c: &mut Cx, h: &mut Habit) -> bool {
    match h {
        Habit::Errand(e) => e.continues(c),
        Habit::Cuddle { owner, at, .. } => {
            c.m().tame()
                && !c.m().sitting
                && c.g.players.get(owner).is_some_and(|p| p.sleep.bed.is_some())
                && !occupied(c, *at)
        }
        Habit::Rear { .. } => false,
        Habit::Caravan { speed, wait } => {
            let id = c.id;
            let Some(e) = head_of(c, id).and_then(|h| c.ent(h)).filter(|e| e.alive) else { return false };
            if !first_is_leashed(c, id, 0) {
                return false;
            }
            if c.dist2_to(&e) > 676.0 {
                if *speed <= 3.0 {
                    *speed *= 1.2;
                    *wait = half(40);
                    return true;
                }
                if *wait == 0 {
                    return false;
                }
            }
            *wait = (*wait - 1).max(0);
            true
        }
        Habit::Follow { whom, .. } => c.ent(*whom).is_some_and(|e| !c.ai().nav.done() && c.dist2_to(&e) > 9.0),
        Habit::Travel { stuck, .. } => {
            !c.ai().nav.done()
                && !*stuck
                && c.m().love_ticks == 0
                && matches!(c.ai().special, Special::Turtle { going_home: false, eggs: false, .. })
        }
        Habit::IntoWater { .. } => !c.ai().nav.done(),
        Habit::Surface { stuck } => {
            !*stuck && !c.bright_outside() && c.ai().in_water && c.m().y < (sea_level(c) - 2) as f64
        }
        Habit::Village { to, .. } => {
            let r = c.dims().0 + 4.0;
            !c.ai().nav.done() && c.dist2(middle(*to)) >= r * r
        }
        Habit::Door { takes, at, time, passed, .. } => {
            if *takes == 0 {
                return false;
            }
            let _ = passed;
            let long = 240.max(*takes);
            let raids = *takes != 6 || in_raid(c);
            let st = c.state(*at);
            raids
                && *time <= long
                && wooden_door(st)
                && get_property(st, "open") != Some("true")
                && c.dist2(middle(*at)) < 4.0
        }
        Habit::Johnny { found } | Habit::Cubs { found } => {
            let r = c.follow_range();
            c.ent(*found).is_some_and(|e| e.alive && e.vulnerable_player() && c.dist2_to(&e) <= r * r)
        }
        Habit::Treasure { stuck, to } => {
            let Some(t) = *to else { return false };
            let y = c.m().y.floor() as i32;
            c.dist2(middle(BlockPos::new(t.x, y, t.z))) >= 16.0 && !*stuck && c.ai().air >= 100
        }
        Habit::SwimWith { whom } => swims(c, *whom) && c.ent(*whom).is_some_and(|e| c.dist2_to(&e) < 256.0),
        Habit::Leap { .. } => {
            let y = c.vel()[1];
            let p = c.ai().pitch;
            (y * y >= 0.03f32 as f64 || p == 0.0 || p.abs() >= 10.0 || !c.ai().in_water) && !c.ai().on_ground
        }
        _ => can_use(c, h),
    }
}

pub fn start(c: &mut Cx, h: &mut Habit) {
    match h {
        Habit::Errand(e) => e.start(c),
        Habit::Cuddle { at, time, .. } => {
            c.aim().sits = false;
            *time = 0;
            let p = *at;
            c.go_to([p.x as f64, p.y as f64, p.z as f64], 1.1f32 as f64);
        }
        Habit::Rear { .. } => {
            let kind = c.name();
            if matches!(kind, "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse") {
                c.mm().keep_mut().rears = 20;
                // getAmbientStandSound
                c.say(&format!("entity.{kind}.ambient"));
            }
        }
        Habit::Shoulder { sat } => *sat = false,
        Habit::Follow { recalc, water, .. } => {
            *recalc = 0;
            let m = &mut c.aim().malus[super::path::PathType::Water as usize];
            *water = std::mem::replace(m, 0.0);
        }
        Habit::Travel { to, stuck } => {
            let r = c.rng();
            let (x, mut y, z) = (r.int(1025) - 512, r.int(9) - 4, r.int(1025) - 512);
            let p = c.pos();
            if y as f64 + p[1] > (sea_level(c) - 1) as f64 {
                y = 0;
            }
            *to = Some(block([p[0] + x as f64, p[1] + y as f64, p[2] + z as f64]));
            *stuck = false;
        }
        Habit::IntoWater { to } => {
            let to = *to;
            c.go_to(to, 1.0);
        }
        Habit::Surface { stuck } => {
            search_land(c, true);
            *stuck = false;
        }
        Habit::Village { to, .. } => {
            let p = *to;
            if !c.go_to([p.x as f64, p.y as f64, p.z as f64], 1.0) {
                if let Some(q) = c.random_pos_towards(10, 7, bottom_center(p), FRAC_PI_2) {
                    c.go_to(q, 1.0);
                }
            }
        }
        Habit::Door { takes, at, way, time, last, passed } => {
            *way = [(at.x as f64 + 0.5 - c.m().x) as f32, (at.z as f64 + 0.5 - c.m().z) as f32];
            (*time, *last, *passed) = (0, -1, false);
            if *takes == 0 {
                let p = *at;
                c.set_door(p, true);
            } else if *takes == 6 {
                c.mm().no_action = 0;
            }
        }
        Habit::Johnny { found } | Habit::Cubs { found } => {
            c.set_target(Some(*found));
            if c.name() == "vindicator" {
                c.mm().no_action = 0;
            }
        }
        Habit::Breathe => finds_air(c),
        Habit::Land => {
            let (p, b) = (c.pos(), c.block());
            let lo = block([p[0] - 2.0, p[1] - 2.0, p[2] - 2.0]);
            let hi = block([p[0] + 2.0, p[1], p[2] + 2.0]);
            let cells = (lo.z..=hi.z)
                .flat_map(move |z| (lo.y..=b.y).flat_map(move |y| (lo.x..=hi.x).map(move |x| BlockPos::new(x, y, z))));
            let found = cells.into_iter().find(|q| wet(c, *q));
            if let Some(q) = found {
                c.aim().mv.to([q.x as f64, q.y as f64, q.z as f64], 1.0);
            }
        }
        Habit::Treasure { stuck, to } => {
            c.aim().nav.stop();
            let b = c.block();
            let wanted = atomic_world::worldgen::data::tag_entries("worldgen/structure", "dolphin_located");
            *to = c.w().source.generator().and_then(|s| s.structures.locate(s, &wanted, b.x, b.z, 50)).map(|f| f.0);
            *stuck = to.is_none();
            if !*stuck {
                c.event(38);
            }
        }
        Habit::SwimWith { whom } => {
            c.rt.add_effect(c.g, *whom, crate::combat::effect_id::DOLPHINS_GRACE, 0, 100);
        }
        Habit::Leap { .. } => {
            let (d, v) = (heading(c), c.vel());
            c.set_vel([v[0] + d[0] as f64 * 0.6, v[1] + 0.7, v[2] + d[1] as f64 * 0.6]);
            c.aim().nav.stop();
        }
        Habit::Play { cooldown } => {
            if let Some(p) = lies_near(c, 8.0, |_| true) {
                c.go_to(p, 1.2f32 as f64);
                c.sound("entity.dolphin.play", 1.0, 1.0);
            }
            *cooldown = 0;
        }
        _ => {}
    }
}

pub fn stop(c: &mut Cx, h: &mut Habit) {
    match h {
        Habit::Errand(e) => e.stop(c),
        Habit::Cuddle { owner, .. } => {
            lie(c, false);
            let rested = c.g.players.get(owner).is_some_and(|p| p.sleep.counter >= 100);
            let t = c.g.day_time(c.dim).rem_euclid(24000);
            // getTimeOfDay between 0.77 and 0.8
            if rested && (22800..23600).contains(&t) && c.rng().f32() < 0.7 {
                morning_gift(c);
            }
            relax(c, false);
            c.aim().nav.stop();
        }
        Habit::Caravan { speed, .. } => {
            let id = c.id;
            if let Some(h) = head_of(c, id) {
                tail(c, h, None);
            }
            if let Special::Llama { head, .. } = &mut c.aim().special {
                *head = None;
            }
            *speed = 2.1;
        }
        Habit::Follow { water, .. } => {
            let a = c.aim();
            a.nav.stop();
            a.malus[super::path::PathType::Water as usize] = *water;
        }
        Habit::Travel { to, .. } => *to = None,
        Habit::Surface { .. } => search_land(c, false),
        Habit::Village { to, seen, n } => {
            if c.ai().nav.done() || c.dist2(middle(*to)) < 16.0 {
                seen[*n as usize % 8] = hash(*to);
                *n = n.wrapping_add(1);
            }
        }
        Habit::Door { takes, at, .. } => {
            if *takes == 0 {
                let p = *at;
                if wooden_door(c.state(p)) {
                    c.set_door(p, false);
                }
            } else {
                progress(c, *at, 255);
            }
        }
        Habit::Johnny { .. } | Habit::Cubs { .. } => c.set_target(None),
        Habit::Treasure { stuck, to } => {
            let y = c.m().y.floor() as i32;
            if *stuck || to.is_none_or(|t| c.dist2(middle(BlockPos::new(t.x, y, t.z))) < 16.0) {
                c.mm().keep_mut().got_fish = false;
            }
        }
        Habit::SwimWith { .. } => c.aim().nav.stop(),
        Habit::Leap { .. } => c.aim().pitch = 0.0,
        Habit::Play { cooldown } => {
            if spits(c) {
                *cooldown = c.ai().tick_count as i32 + c.rng().int(100);
            }
        }
        _ => {}
    }
}

/// `destroyBlockProgress`
fn progress(c: &mut Cx, p: BlockPos, stage: u8) {
    let id = c.id;
    let pkt = atomic_protocol::packets::encode_block_destruction(id, p, stage, c.rt.compression());
    c.g.broadcast_near(c.dim, p, 32.0, id, pkt);
}

pub fn run(c: &mut Cx, h: &mut Habit) {
    match h {
        Habit::Errand(e) => e.run(c),
        Habit::Cuddle { owner, at, time } => {
            let Some(o) = c.ent(*owner) else { return };
            c.aim().sits = false;
            let p = *at;
            c.go_to([p.x as f64, p.y as f64, p.z as f64], 1.1f32 as f64);
            if c.dist2_to(&o) < 2.5 {
                *time += 1;
                if *time > half(16) {
                    lie(c, true);
                    relax(c, false);
                } else {
                    c.face(&o, 45.0, 45.0);
                    relax(c, true);
                }
            } else {
                lie(c, false);
            }
        }
        Habit::Caravan { speed, .. } => {
            let id = c.id;
            let Some(e) = head_of(c, id).and_then(|h| c.ent(h)) else { return };
            let p = c.pos();
            let d = [e.x - p[0], e.y - p[1], e.z - p[2]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let k = if l < 1.0e-5 { 0.0 } else { (l - 2.0).max(0.0) / l };
            let v = *speed;
            c.go_to([p[0] + d[0] * k, p[1] + d[1] * k, p[2] + d[2] * k], v);
        }
        Habit::Shoulder { sat } => {
            let id = c.id;
            if *sat || c.ai().sits || leashed(c, id) {
                return;
            }
            let Some(o) = c.m().owner().and_then(|o| c.ent(o)).filter(|o| o.player) else { return };
            if c.bb().intersects(&o.bb()) {
                *sat = c.rt.onto_shoulder(c.g, id, o.id);
            }
        }
        Habit::Follow { whom, recalc, .. } => {
            let id = c.id;
            let Some(e) = c.ent(*whom).filter(|_| !leashed(c, id)) else { return };
            c.look_at_ent(&e, 10.0, 40.0);
            *recalc -= 1;
            if *recalc > 0 {
                return;
            }
            *recalc = half(10);
            let d = c.dist2_to(&e);
            if d > 9.0 {
                c.go_to_ent(&e, 1.0);
                return;
            }
            c.aim().nav.stop();
            let p = c.pos();
            let eyes =
                index_of(c.g, e.id).and_then(|i| c.g.mobs[i].ai.as_ref()).map(|a| [a.look.x, a.look.y, a.look.z]);
            if d <= 3.0 || eyes == Some(p) {
                c.go_to([p[0] - (e.x - p[0]), p[1], p[2] - (e.z - p[2])], 1.0);
            }
        }
        Habit::Travel { to, stuck } => {
            let Some(t) = *to else {
                *stuck = true;
                return;
            };
            if !c.ai().nav.done() {
                return;
            }
            let v = bottom_center(t);
            let p = c
                .random_pos_towards(16, 3, v, (std::f32::consts::PI / 10.0) as f64)
                .or_else(|| c.random_pos_towards(8, 7, v, FRAC_PI_2));
            match p {
                Some(p) => {
                    c.go_to(p, 1.0);
                }
                None => *stuck = true,
            }
        }
        Habit::Surface { stuck } => {
            let sea = sea_level(c);
            let p = c.pos();
            let close = c
                .ai()
                .nav
                .path
                .as_ref()
                .and_then(|q| q.nodes.last())
                .is_some_and(|n| c.dist2([n.x as f64, n.y as f64, n.z as f64]) < 4.0);
            if p[1] < (sea - 1) as f64 && (c.ai().nav.done() || close) {
                match c.random_pos_towards(4, 8, [p[0], (sea - 1) as f64, p[2]], FRAC_PI_2) {
                    Some(q) => {
                        c.go_to(q, 1.0);
                    }
                    None => *stuck = true,
                }
            }
        }
        Habit::Door { takes, at, way, time, last, passed } => {
            let p = *at;
            let to = [(p.x as f64 + 0.5 - c.m().x) as f32, (p.z as f64 + 0.5 - c.m().z) as f32];
            *passed |= way[0] * to[0] + way[1] * to[1] < 0.0;
            if *takes == 0 {
                return;
            }
            if c.rng().int(20) == 0 {
                c.g.level_event(c.dim, 1019, p, 0, false, c.rt.compression());
                if c.ai().swing == 0 {
                    c.swing();
                }
            }
            *time += 1;
            let long = 240.max(*takes);
            let i = (*time as f32 / long as f32 * 10.0) as i32;
            if i != *last {
                progress(c, p, i as u8);
                *last = i;
            }
            if *time == long && c.may_alter(p) {
                let st = c.state(p);
                c.set_block(p, blocks::AIR, 3);
                c.g.level_event(c.dim, 1021, p, 0, false, c.rt.compression());
                c.g.level_event(c.dim, 2001, p, st as i32, false, c.rt.compression());
            }
        }
        Habit::Breathe => {
            finds_air(c);
            let a = c.ai();
            let to = [a.xxa as f64, 0.0, a.zza as f64];
            move_relative(c, 0.02, to);
            super::living::do_move(c);
        }
        Habit::Treasure { stuck, to } => {
            let Some(t) = *to else { return };
            let close = c
                .ai()
                .nav
                .path
                .as_ref()
                .and_then(|q| q.nodes.last())
                .is_some_and(|n| c.dist2([n.x as f64 + 0.5, n.y as f64 + 0.5, n.z as f64 + 0.5]) < 144.0);
            if !close && !c.ai().nav.done() {
                return;
            }
            let v = middle(t);
            let mut p = c.random_pos_towards(16, 1, v, PI / 8.0).or_else(|| c.random_pos_towards(8, 4, v, FRAC_PI_2));
            if p.is_some_and(|p| !wet(c, block(p))) {
                p = c.random_pos_towards(8, 5, v, FRAC_PI_2);
            }
            let Some(p) = p else {
                *stuck = true;
                return;
            };
            c.look_at(p, 21.0, 1.0);
            c.go_to(p, 1.3);
            if c.rng().int(half(80)) == 0 {
                c.event(38);
            }
        }
        Habit::SwimWith { whom } => {
            let Some(e) = c.ent(*whom) else { return };
            c.look_at_ent(&e, 21.0, 1.0);
            if c.dist2_to(&e) < 6.25 {
                c.aim().nav.stop();
            } else {
                c.go_to_ent(&e, 4.0);
            }
            if swims(c, *whom) && c.rng().int(6) == 0 {
                c.rt.add_effect(c.g, *whom, crate::combat::effect_id::DOLPHINS_GRACE, 0, 100);
            }
        }
        Habit::Leap { breached } => {
            if !*breached && wet(c, c.block()) {
                *breached = true;
                c.sound("entity.dolphin.jump", 1.0, 1.0);
            }
            let v = c.vel();
            let a = c.aim();
            if v[1] * v[1] < 0.03f32 as f64 && a.pitch != 0.0 {
                a.pitch *= 0.8;
            } else {
                let flat = (v[0] * v[0] + v[2] * v[2]).sqrt();
                if flat * flat + v[1] * v[1] > 1.0e-10 {
                    a.pitch = ((-v[1]).atan2(flat) * 180.0 / std::f32::consts::PI as f64) as f32;
                }
            }
        }
        Habit::Play { .. } => {
            if !spits(c) {
                if let Some(p) = lies_near(c, 8.0, |_| true) {
                    c.go_to(p, 1.2f32 as f64);
                }
            }
        }
        _ => {}
    }
}

/// `BreathAirGoal.findAirPosition`
fn finds_air(c: &mut Cx) {
    let p = c.pos();
    let (lo, hi) = (block([p[0] - 1.0, p[1], p[2] - 1.0]), block([p[0] + 1.0, p[1] + 8.0, p[2] + 1.0]));
    let mut found = None;
    'all: for z in lo.z..=hi.z {
        for y in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                let q = BlockPos::new(x, y, z);
                let st = c.state(q);
                if (state_bits::fluid_kind(st) == 0 || blocks::is_bubble_column(st))
                    && atomic_data::collision_boxes(st).is_empty()
                {
                    found = Some(q);
                    break 'all;
                }
            }
        }
    }
    let q = found.unwrap_or_else(|| block([p[0], p[1] + 8.0, p[2]]));
    c.go_to([q.x as f64, q.y as f64 + 1.0, q.z as f64], 1.0);
}

/// `PlayWithItemsGoal.drop`
fn spits(c: &mut Cx) -> bool {
    let s = c.m().worn(0);
    if s.is_empty() {
        return false;
    }
    let (p, y) = (c.pos(), c.eye_y() - 0.3f32 as f64);
    let (yaw, pitch) = (c.m().yaw * RAD, c.ai().pitch * RAD);
    let f = c.rng().f32() * std::f32::consts::TAU;
    let f1 = 0.02 * c.rng().f32();
    c.rt.spawn_dropped_item_locked(c.g, c.dim, s, p[0], y, p[2]);
    if let Some(i) = c.g.dropped_items.last_mut() {
        i.pickup_delay = 40;
        i.vx = (0.3 * -sin(yaw) * cos(pitch) + cos(f) * f1) as f64;
        i.vy = (0.3 * sin(pitch) * 1.5) as f64;
        i.vz = (0.3 * cos(yaw) * cos(pitch) + sin(f) * f1) as f64;
    }
    c.mm().wear(0, ItemStack::EMPTY);
    true
}

/// `giveMorningGift`
fn morning_gift(c: &mut Cx) {
    let b = c.block();
    let r = c.rng();
    let to = [(b.x + r.int(11) - 5) as f64, (b.y + r.int(5) - 2) as f64, (b.z + r.int(11) - 5) as f64];
    // randomTeleport: down to something solid, if there is room
    let mut q = block(to);
    while q.y > c.dim.min_y() && !state_bits::blocks_motion(c.state(rel(q, Dir::Down))) {
        q.y -= 1;
    }
    let p = c.pos();
    let at = [to[0], q.y as f64, to[2]];
    let bb = c.bb().moved([at[0] - p[0], at[1] - p[1], at[2] - p[2]]);
    if q.y > c.dim.min_y() && block_collisions(c.w(), &bb).is_empty() && !wet(c, q) {
        let m = c.mm();
        (m.x, m.y, m.z) = (at[0], at[1], at[2]);
        c.aim().nav.stop();
    }
    let b = c.block();
    let yaw = c.ai().body_yaw * RAD;
    for i in super::beasts::gift(c, "gameplay/cat_morning_gift") {
        c.rt.spawn_dropped_item_locked(
            c.g,
            c.dim,
            i,
            b.x as f64 - sin(yaw) as f64,
            b.y as f64,
            b.z as f64 + cos(yaw) as f64,
        );
    }
}

/// The killer bunny of Caerbannog
pub fn evil(m: &WorldMob) -> bool {
    m.variant == 99 && m.def().name == "rabbit"
}

fn bear<'a>(c: &'a mut Cx) -> Option<(&'a mut bool, &'a mut u8)> {
    match &mut c.aim().special {
        Special::Bear { stands, warned } => Some((stands, warned)),
        _ => None,
    }
}

pub fn rears_up(c: &mut Cx, on: bool) {
    if let Some((stands, _)) = bear(c) {
        *stands = on;
    }
}

/// `playWarningSound`
pub fn warns(c: &mut Cx) {
    if let Some((_, warned)) = bear(c).filter(|b| *b.1 == 0) {
        *warned = 40;
        c.say("entity.polar_bear.warning");
    }
}

/// `PufferfishPuffGoal.canUse`: somebody it should be afraid of.
pub fn puffs(c: &mut Cx) -> bool {
    let b = c.bb().inflate(2.0);
    let l: Vec<Ent> = c.mobs_in(&b).chain(c.players().filter(|p| p.alive && p.bb().intersects(&b))).collect();
    let cond = Cond { see: false, invisible: false, ..PEACEFUL };
    l.into_iter().any(|e| {
        let calm = if e.player {
            !e.vulnerable_player()
        } else {
            atomic_data::entity_def(e.kind)
                .is_some_and(|d| atomic_world::vdata::tag("entity_type", "not_scary_for_pufferfish").contains(&d.name))
        };
        !calm && c.test(cond, &e)
    })
}

/// Begins to swell, or stops.
pub fn swells(c: &mut Cx, on: Option<i32>) {
    if let Special::Puffer { swells, shrinks } = &mut c.aim().special {
        *swells = on.unwrap_or(0);
        if on.is_some() {
            *shrinks = 0;
        }
    }
}

/// `getPuffState`
pub fn puffed(m: &WorldMob) -> i32 {
    super::hurt::note(m, "PuffState").clamp(0.0, 2.0) as i32
}

fn puff_tick(c: &mut Cx) {
    let Special::Puffer { mut swells, mut shrinks } = c.ai().special else { return };
    let size = puffed(c.m());
    let mut to = size;
    if swells > 0 {
        if size == 0 || swells > 40 && size == 1 {
            to = size + 1;
        }
        swells += 1;
    } else if size != 0 {
        if shrinks > 60 && size == 2 || shrinks > 100 && size == 1 {
            to = size - 1;
        }
        shrinks += 1;
    }
    c.aim().special = Special::Puffer { swells, shrinks };
    if to != size {
        c.say(if to > size { "entity.puffer_fish.blow_up" } else { "entity.puffer_fish.blow_out" });
        super::raids::set_note(c.mm(), "PuffState", Tag::Int(to));
    }
    if to > 0 {
        let b = c.bb().inflate(0.3);
        let cond = Cond { see: false, invisible: false, ..COMBAT };
        let l: Vec<Ent> = c.mobs_in(&b).filter(|e| e.alive && !e.stand()).collect();
        for e in l {
            let calm = atomic_data::entity_def(e.kind)
                .is_some_and(|d| atomic_world::vdata::tag("entity_type", "not_scary_for_pufferfish").contains(&d.name));
            if !calm && c.test(cond, &e) && c.hurt(&e, 1.0 + to as f32, "mob_attack") {
                c.rt.add_effect(c.g, e.id, crate::combat::effect_id::POISON, 0, 60 * to);
                c.sound("entity.puffer_fish.sting", 1.0, 1.0);
            }
        }
    }
}

/// `setSprinting`
fn sprints(c: &mut Cx, on: bool) {
    use crate::vanilla::attributes::{attr, get, get_mut, Modifier, Op};
    const ID: &str = "minecraft:sprinting";
    let m = c.mm();
    let has = m
        .ext
        .as_ref()
        .and_then(|e| get(&e.attributes, attr::MOVEMENT_SPEED))
        .is_some_and(|a| a.modifiers.iter().any(|x| x.id == ID));
    if on != has {
        let a = get_mut(&mut m.ext_mut().attributes, attr::MOVEMENT_SPEED);
        a.modifiers.retain(|x| x.id != ID);
        if on {
            a.modifiers.push(Modifier { id: ID.into(), amount: 0.3f32 as f64, op: Op::AddMultipliedTotal });
        }
    }
}

/// `customServerAiStep` of cats and ocelots: they duck when they sneak up and run when they flee.
pub fn cat_step(c: &mut Cx) {
    let mv = c.ai().mv;
    let speed = if mv.has_wanted() { mv.speed } else { 0.0 };
    c.aim().pose = if speed == 0.6 { 5 } else { 0 };
    sprints(c, speed == 1.33);
}

/// What single kinds do at the end of a tick; false when it was their last.
pub fn tick(c: &mut Cx, no_ai: bool) -> bool {
    match c.name() {
        "cat" => {
            let t = c.ai().tick_count;
            let begs = c.ai().goals.iter().any(|s| s.running && matches!(s.goal, super::goals::Goal::Tempt { .. }));
            if begs && !c.m().tame() && t % 100 == 0 {
                c.sound("entity.cat.beg_for_food", 1.0, 1.0);
            }
            if matches!(c.ai().special, Special::Cat { lies, relaxes } if lies || relaxes) && t % 5 == 0 {
                let vol = 0.6 + 0.4 * (c.rng().f32() - c.rng().f32());
                c.sound("entity.cat.purr", vol, 1.0);
            }
        }
        "skeleton_horse" if !no_ai && super::hurt::note(c.m(), "SkeletonTrap") != 0.0 => {
            if c.players().any(|p| p.alive && !p.spectator() && c.dist2_to(&p) < 100.0) {
                let i = c.i;
                c.rt.spring_trap(c.g, i);
                return c.sync();
            }
        }
        "polar_bear" => {
            if let Some((_, warned)) = bear(c) {
                *warned = warned.saturating_sub(1);
            }
        }
        "pufferfish" if !no_ai => puff_tick(c),
        "rabbit" if !no_ai => {
            let left = super::hurt::note(c.m(), "MoreCarrotTicks") as i32;
            if left > 0 {
                let left = (left - c.rng().int(3)).max(0);
                super::raids::set_note(c.mm(), "MoreCarrotTicks", Tag::Int(left));
            }
        }
        "turtle" => {
            if let Special::Turtle { laying, .. } = c.ai().special {
                let b = c.block();
                let below = c.state(rel(b, Dir::Down));
                if laying >= 1 && laying % 5 == 0 && tagged(below, "sand") {
                    c.g.level_event(c.dim, 2001, b, below as i32, false, c.rt.compression());
                    let id = c.id;
                    c.g.entity_event(Event::EntityAction, id, id);
                }
            }
        }
        "parrot" => {
            if c.rng().int(400) == 0 {
                let (dim, b) = (c.dim, c.bb());
                let mut r = super::Rng(c.rng().next());
                if let Some(s) = crate::vanilla::shoulders::imitate(c.g, dim, &b, &mut r) {
                    let pitch = crate::vanilla::shoulders::pitch(&mut r);
                    c.sound(&s, 0.7, pitch);
                }
            }
            let v = c.vel();
            if !c.ai().on_ground && v[1] < 0.0 {
                c.set_vel([v[0], v[1] * 0.6, v[2]]);
            }
        }
        "dolphin" => {
            if no_ai {
                c.aim().air = super::kinds::max_air("dolphin");
                return true;
            }
            let damp = c.ai().in_water || c.in_rain();
            let has = c
                .m()
                .keep
                .as_ref()
                .and_then(|k| k.nbt.as_ref())
                .and_then(|n| n.get("Moistness"))
                .and_then(Tag::as_f64)
                .unwrap_or(2400.0) as i32;
            let left = if damp { 2400 } else { has - 1 };
            if left != has {
                super::raids::set_note(c.mm(), "Moistness", Tag::Int(left));
            }
            if damp {
                return true;
            }
            if left <= 0 && !c.hurt_me(1.0, "dry_out") {
                return false;
            }
            if c.ai().on_ground {
                let r = c.rng();
                let (x, z, yaw) = ((r.f32() * 2.0 - 1.0) * 0.2, (r.f32() * 2.0 - 1.0) * 0.2, r.f32() * 360.0);
                let v = c.vel();
                c.set_vel([v[0] + x as f64, v[1] + 0.5, v[2] + z as f64]);
                c.mm().yaw = yaw;
                c.aim().on_ground = false;
            }
        }
        _ => {}
    }
    true
}
